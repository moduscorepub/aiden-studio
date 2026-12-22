//! The Companion page: the assistant's preferences ([`CompanionSettings`]): Agent
//! (her model, her memory folder), Voice and Scheduled.

use std::collections::BTreeSet;

use aiden_kit::{
	MenuItem, SubmitPolicy, TextArea, TextAreaAction,
	prefs::{Steps, actions, section, stepper, switch, text},
};
use aiden_ui::{Document, Event, NodeId, Tag, ui};
use aiden_companion::schedule::TaskId;
use aiden_studio_icons::Icon;

use super::{
	super::{
		companion::tasks::{self, TaskEdit, TaskRow},
		commands::Command,
		menus,
		touch::{self, Haptic},
	},
	AidenPrefsModel, kit,
};
use crate::{
	settings::companion::{CompanionSettings, DEFAULT_MODEL, MAX_HEARTBEAT_MINUTES},
	view::Aiden,
};

/// Scheduled task disclosures and the unsaved inline editor.
#[derive(Default)]
pub(super) struct TaskPrefs {
	expanded: BTreeSet<TaskId>,
	editor:   Option<Editor>,
	deleting: Option<TaskId>,
}

impl TaskPrefs {
	/// Shows task `id`'s run history ([`super::open_companion_tasks`]).
	pub(super) fn expand(&mut self, id: TaskId) {
		self.expanded.insert(id);
	}
}

/// One task's unsaved fields and validation error.
struct Editor {
	id:     TaskId,
	title:  String,
	when:   String,
	prompt: String,
	check:  String,
	error:  Option<String>,
}

/// Builds the page.
pub fn build(doc: &mut Document, prefs: kit::Prefs, model: &mut AidenPrefsModel) {
	let sec = section(doc, prefs, &aiden_i18n::tr!("prefs.companion.agent"));
	text(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.companion.model"),
		&aiden_i18n::tr!("prefs.companion.the_omp_model_companion_thinks_with_a"),
		DEFAULT_MODEL,
		|s| s.companion.model.clone(),
		|s, v| v.trim().clone_into(&mut s.companion.model),
	);
	let ctl = actions(
		doc,
		prefs,
		sec,
		&aiden_i18n::tr!("prefs.companion.memory"),
		&aiden_i18n::tr!("prefs.companion.markdown_companion_reads_at_the_start_of"),
	);
	let mem_btn = doc.create(Tag::Button);
	doc.append(ctl, mem_btn);
	ui!(patch doc, mem_btn =>
		<button class="btn sm" on:click={|doc: &mut Document, _| crate::view::defer(doc, open_memory)}><i:folder/>{aiden_i18n::tr!("prefs.companion.open_memory")}</button>
	);
	let new_btn = doc.create(Tag::Button);
	doc.append(ctl, new_btn);
	ui!(patch doc, new_btn =>
		<button class="btn sm" title={Command::CompanionNewConversation.title()}
			on:click={|doc: &mut Document, _| crate::view::defer(doc, |app| Command::CompanionNewConversation.run(app))}><i:sparkle/>{aiden_i18n::tr!("prefs.companion.new_conversation")}</button>
	);

	// The realtime voice runs on omp's machine: only a Companion in this process
	// has it.
	if model.companion_thinks_here {
		voice(doc, prefs, model);
	}

	let sec = section(doc, prefs, &aiden_i18n::tr!("prefs.companion.scheduled"));
	doc.set_attr(sec, "id", "companion-scheduled");
	scheduled(doc, prefs, model, sec);
}

/// Builds the Voice section.
fn voice(doc: &mut Document, prefs: kit::Prefs, model: &mut AidenPrefsModel) {
	let sec = section(doc, prefs, &aiden_i18n::tr!("prefs.companion.voice"));
	text(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.companion.voice"),
		&aiden_i18n::tr!("prefs.companion.the_realtime_voice_the_microphone_talks_to"),
		&aiden_i18n::tr!("prefs.companion.omp_s_voice"),
		|s| s.companion.voice.clone(),
		|s, v| v.trim().clone_into(&mut s.companion.voice),
	);
	switch(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.companion.start_with_voice"),
		&aiden_i18n::tr!("prefs.companion.opening_companion_turns_the_microphone_on_so"),
		|s| s.companion.voice_on_open,
		|s, v| s.companion.voice_on_open = v,
	);
}

/// Builds the heartbeat's existing interval setting inside its task.
fn heartbeat(doc: &mut Document, prefs: kit::Prefs, model: &mut AidenPrefsModel, sec: NodeId) {
	stepper(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.companion.every"),
		&aiden_i18n::tr!("prefs.companion.companion_goes_through_heartbeat_md_this_often"),
		|s| i64::from(s.companion.heartbeat),
		|s, v| s.companion.heartbeat = u32::try_from(v.max(0)).unwrap_or(0),
		Steps::new(0, i64::from(MAX_HEARTBEAT_MINUTES), 5)
			.unit(aiden_i18n::tr!("prefs.units.min"))
			.zero(aiden_i18n::tr!("prefs.zero.off")),
	);
}

/// Builds task rows with their inline history and editor.
fn scheduled(doc: &mut Document, prefs: kit::Prefs, model: &mut AidenPrefsModel, sec: NodeId) {
	let rows = std::mem::take(&mut model.companion_rows);
	let list = doc.create(Tag::Ul);
	doc.append(sec, list);
	ui!(patch doc, list => <ul class="tn-ct-list"/>);
	let empty = rows.iter().all(|r| r.id == TaskId(0));
	for row in &rows {
		task(doc, prefs, model, list, row);
	}
	model.companion_rows = rows;
	if empty {
		aiden_kit::prefs::empty(
			doc,
			sec,
			&aiden_i18n::tr!("prefs.companion.ask_companion_to_schedule_a_reminder_or"),
		);
	}
}

/// Builds a task and its management controls.
fn task(
	doc: &mut Document,
	prefs: kit::Prefs,
	model: &mut AidenPrefsModel,
	list: NodeId,
	row: &TaskRow,
) {
	let id = row.id;
	let expanded = model.companion.expanded.contains(&id);
	let editing = model.companion.editor.as_ref().is_some_and(|e| e.id == id);
	let line = row.state.clone().unwrap_or_else(|| {
		row.next.as_ref().map_or_else(
			|| row.trigger.clone(),
			|n| {
				aiden_i18n::tr!(
					"prefs.companion.trigger_next_n",
					trigger = aiden_i18n::Arg::display(&(row.trigger)),
					n = aiden_i18n::Arg::display(&(n))
				)
			},
		)
	});
	if model.phone {
		let details = phone_card(doc, prefs, list, row, &line, expanded);
		if id == TaskId(0) {
			heartbeat(doc, prefs, model, details);
		}
		task_details(doc, prefs, model, id, details, &row.runs, expanded, editing);
		return;
	}
	let mut last = NodeId::default();
	let mut acts = NodeId::default();
	let mut details = NodeId::default();
	let li = doc.create(Tag::Li);
	doc.append(list, li);
	ui!(patch doc, li =>
		<li class="tn-ct" data-task={id.0.to_string()}>
			<div class="tn-ct-head">
				<button class="tn-ct-title" aria-expanded={expanded.to_string()}
					title={aiden_i18n::tr!("prefs.companion.run_history_for_title", title = aiden_i18n::Arg::display(&(row.title)))}
					on:click={move |doc: &mut Document, _| {
						super::with_model(doc, prefs, |m| {
							if !m.companion.expanded.remove(&id) {
								m.companion.expanded.insert(id);
							}
						});
						kit::refresh(doc, prefs);
						crate::view::defer(doc, Aiden::render);
					}}>{row.title.clone()}</button>
				<span class="dim">{format!("· {}", row.by)}</span>
				<span class="dim">{if row.window_here {
					String::new()
				} else {
					aiden_i18n::tr!("prefs.companion.window_window", window = aiden_i18n::Arg::display(&(if row.window.is_empty() { "1" } else { &row.window })))
				}}</span>
			</div>
			<div class="tn-ct-meta">{line}</div>
			<div ref={&mut last} class="tn-ct-meta"/>
			<div ref={&mut acts} class="tn-ct-acts"/>
			<div ref={&mut details}/>
		</li>
	);
	if let Some(last_line) = &row.last {
		doc.set_text(last, last_line);
	}
	let paused = row.paused;
	let run_btn = doc.create(Tag::Button);
	doc.append(acts, run_btn);
	ui!(patch doc, run_btn =>
		<button class="btn quiet sm" title={aiden_i18n::tr!("prefs.companion.run_this_task_now")}
			on:click={move |doc: &mut Document, _| {
				crate::view::defer(doc, move |app| {
					tasks::run_now(app, id);
					app.render();
				});
			}}>{aiden_i18n::tr!("prefs.companion.run_now")}</button>
	);
	let pause_btn = doc.create(Tag::Button);
	doc.append(acts, pause_btn);
	ui!(patch doc, pause_btn =>
		<button class="btn quiet sm" title={aiden_i18n::tr!("prefs.companion.pause_or_resume_this_task")}
			on:click={move |doc: &mut Document, _| {
				crate::view::defer(doc, move |app| {
					tasks::set_paused(app, id, !paused);
					super::refresh(app);
					app.render();
				});
			}}>
			{if paused { aiden_i18n::tr!("prefs.companion.resume") } else { aiden_i18n::tr!("prefs.companion.pause") }}</button>
	);
	if id == TaskId(0) {
		heartbeat(doc, prefs, model, details);
	} else {
		let edit_btn = doc.create(Tag::Button);
		doc.append(acts, edit_btn);
		ui!(patch doc, edit_btn =>
			<button class="btn quiet sm" title={aiden_i18n::tr!("prefs.companion.edit_this_task")}
				on:click={move |doc: &mut Document, _| start_edit(doc, prefs, id)}>{aiden_i18n::tr!("prefs.companion.edit")}</button>
		);
		let del_btn = doc.create(Tag::Button);
		doc.append(acts, del_btn);
		ui!(patch doc, del_btn =>
			<button class="btn quiet sm" title={aiden_i18n::tr!("prefs.companion.delete_this_scheduled_task")}
				on:click={move |doc: &mut Document, _| {
					super::with_model(doc, prefs, |m| m.companion.deleting = Some(id));
					kit::refresh(doc, prefs);
					crate::view::defer(doc, Aiden::render);
				}}>{aiden_i18n::tr!("prefs.companion.delete")}</button>
		);
	}
	task_details(doc, prefs, model, id, details, &row.runs, expanded, editing);
}

/// The phone's card for task `row` under `list` (status `line`): its title
/// and status over an Active switch, the last run, then Run now, Edit and
/// ⋯ (history, delete). Returns the slot for its details.
fn phone_card(
	doc: &mut Document,
	prefs: kit::Prefs,
	list: NodeId,
	row: &TaskRow,
	line: &str,
	expanded: bool,
) -> NodeId {
	let id = row.id;
	let active = !row.paused;
	let failing = row
		.state
		.as_deref()
		.is_some_and(|s| s.to_lowercase().contains("fail"));
	let title = row.title.clone();
	let mut last = NodeId::default();
	let mut details = NodeId::default();
	let li = doc.create(Tag::Li);
	doc.append(list, li);
	ui!(patch doc, li =>
		<li class="tn-ct tn-ct-card" data-task={id.0.to_string()}>
			<div class="tn-ct-top">
				<div class="tn-ct-tx">
					<div class="tn-ct-name">
						<span class="tn-ct-title">{title.clone()}</span>
						if failing { <span class="tn-ct-bad">{aiden_i18n::tr!("prefs.companion.failing")}</span> }
					</div>
					<div class="tn-ct-meta">{line.to_owned()}</div>
				</div>
				<button class="pf-sw tn-ct-sw" class:on={active} role="switch"
					aria-checked={active.to_string()} aria-label={aiden_i18n::tr!("prefs.companion.title_active", title = aiden_i18n::Arg::display(&(title)))}
					on:click={move |doc: &mut Document, _| {
						crate::view::defer(doc, move |app| {
							touch::haptic(app, Haptic::Selection);
							tasks::set_paused(app, id, active);
							super::refresh(app);
							app.render();
						});
					}}><i class="knob"/></button>
			</div>
			<div ref={&mut last} class="tn-ct-last"/>
			<div class="tn-ct-acts">
				<button class="tn-ct-run tp-press tp-btn" title={aiden_i18n::tr!("prefs.companion.run_this_task_now")}
					on:click={move |doc: &mut Document, _| {
						crate::view::defer(doc, move |app| {
							touch::haptic(app, Haptic::Light);
							tasks::run_now(app, id);
							app.render();
						});
					}}>{aiden_i18n::tr!("prefs.companion.run_now_2")}</button>
				if id != TaskId(0) {
					<button class="tn-ct-edit tp-press tp-btn" title={aiden_i18n::tr!("prefs.companion.edit_this_task")}
						on:click={move |doc: &mut Document, _| start_edit(doc, prefs, id)}>{aiden_i18n::tr!("prefs.companion.edit_2")}</button>
				}
				<button class="tn-ct-more tp-press tp-btn" aria-label={aiden_i18n::tr!("prefs.companion.more_for_title", title = aiden_i18n::Arg::display(&(title)))}
					aria-haspopup="menu"
					on:click={move |doc: &mut Document, ev: &mut Event| more_menu(doc, prefs, ev.current, id, expanded)}>
					<i:more/></button>
			</div>
			<div ref={&mut details}/>
		</li>
	);
	match &row.last {
		Some(last_line) => doc.set_text(last, last_line),
		None => doc.remove(last),
	}
	details
}

/// The ⋯ menu of task `id` under `anchor`: its run history (shown or not)
/// and, for a task of its own, Delete.
fn more_menu(doc: &mut Document, prefs: kit::Prefs, anchor: NodeId, id: TaskId, expanded: bool) {
	let title = super::with_model(doc, prefs, |m| {
		m.companion_rows
			.iter()
			.find(|r| r.id == id)
			.map(|r| r.title.clone())
			.unwrap_or_default()
	});
	let history = MenuItem::new(if expanded {
		aiden_i18n::tr!("prefs.companion.hide_run_history")
	} else {
		aiden_i18n::tr!("prefs.companion.show_run_history")
	});
	let mut items = vec![history.on_click(move |doc: &mut Document| {
		super::with_model(doc, prefs, |m| {
			if !m.companion.expanded.remove(&id) {
				m.companion.expanded.insert(id);
			}
		});
		kit::refresh(doc, prefs);
		crate::view::defer(doc, Aiden::render);
	})];
	if id != TaskId(0) {
		items.push(
			MenuItem::new(aiden_i18n::tr!(
				"prefs.companion.delete_title_ellipsis",
				title = aiden_i18n::Arg::display(&(title))
			))
			.on_click(move |doc: &mut Document| {
				super::with_model(doc, prefs, |m| m.companion.deleting = Some(id));
				kit::refresh(doc, prefs);
				crate::view::defer(doc, |app| {
					touch::haptic(app, Haptic::Warning);
					app.render();
				});
			}),
		);
	}
	crate::view::defer(doc, move |app| {
		menus::toggle_below(app, anchor, items);
	});
}

/// Task `id`'s details in `details`: the delete confirmation, its run
/// history (`expanded`) and its editor (`editing`).
fn task_details(
	doc: &mut Document,
	prefs: kit::Prefs,
	model: &AidenPrefsModel,
	id: TaskId,
	details: NodeId,
	runs: &[String],
	expanded: bool,
	editing: bool,
) {
	if model.companion.deleting == Some(id) {
		let confirm = doc.create(Tag::Div);
		doc.append(details, confirm);
		ui!(patch doc, confirm =>
			<div class="tn-ct-editor" role="group" aria-label={aiden_i18n::tr!("prefs.companion.confirm_task_deletion")}>
				<p>{aiden_i18n::tr!("prefs.companion.delete_this_task_it_will_no_longer")}</p>
				<div class="tn-ct-acts">
					<button class="btn sm" on:click={move |doc: &mut Document, _| {
						super::with_model(doc, prefs, |m| {
							m.companion.deleting = None;
							if m.companion.editor.as_ref().is_some_and(|e| e.id == id) {
								m.companion.editor = None;
							}
						});
						crate::view::defer(doc, move |app| {
							tasks::remove(app, id);
							super::refresh(app);
							app.render();
						});
					}}>{aiden_i18n::tr!("prefs.companion.delete_task")}</button>
					<button class="btn quiet sm" on:click={move |doc: &mut Document, _| {
						super::with_model(doc, prefs, |m| m.companion.deleting = None);
						kit::refresh(doc, prefs);
						crate::view::defer(doc, Aiden::render);
					}}>{aiden_i18n::tr!("prefs.companion.keep_task")}</button>
				</div>
			</div>
		);
	}
	if expanded {
		let history = doc.create(Tag::Ul);
		doc.append(details, history);
		ui!(patch doc, history =>
			<ul class="tn-ct-history" aria-label={aiden_i18n::tr!("prefs.companion.recent_runs")}/>
		);
		if runs.is_empty() {
			let empty_li = doc.create(Tag::Li);
			doc.append(history, empty_li);
			ui!(patch doc, empty_li => <li class="dim">{aiden_i18n::tr!("prefs.companion.no_runs_yet")}</li>);
		}
		for run in runs {
			let item = doc.create(Tag::Li);
			doc.append(history, item);
			ui!(patch doc, item => <li>{run.clone()}</li>);
		}
	}
	if editing {
		editor(doc, prefs, model, details);
	}
}

/// Opens an editor without changing the stored task.
fn start_edit(doc: &mut Document, prefs: kit::Prefs, id: TaskId) {
	let opened = super::with_model(doc, prefs, |m| {
		let Some(row) = m.companion_rows.iter().find(|row| row.id == id) else {
			return false;
		};
		m.companion.editor = Some(Editor {
			id,
			title: row.title.clone(),
			when: row.when.clone(),
			prompt: row.prompt.clone().unwrap_or_default(),
			check: row.check.clone().unwrap_or_default(),
			error: None,
		});
		true
	});
	if opened {
		kit::refresh(doc, prefs);
		crate::view::defer(doc, Aiden::render);
	}
}

/// Builds labeled fields; edits stay intact when a run rebuilds the page.
fn editor(doc: &mut Document, prefs: kit::Prefs, model: &AidenPrefsModel, parent: NodeId) {
	let Some(e) = model.companion.editor.as_ref() else {
		return;
	};
	let values = [e.title.clone(), e.when.clone(), e.prompt.clone(), e.check.clone()];
	let error = e.error.clone();
	let form = doc.create(Tag::Div);
	doc.append(parent, form);
	ui!(patch doc, form => <div class="tn-ct-editor"/>);
	for (index, (label, value)) in [
		aiden_i18n::tr!("prefs.companion.title"),
		aiden_i18n::tr!("prefs.companion.when"),
		aiden_i18n::tr!("prefs.companion.prompt"),
		aiden_i18n::tr!("prefs.companion.check"),
	]
	.into_iter()
	.zip(values)
	.enumerate()
	{
		let wrap = doc.create(Tag::Label);
		doc.append(form, wrap);
		ui!(patch doc, wrap => <label class="tn-ct-field"><span>{label.as_ref()}</span></label>);
		if index < 2 {
			let input = doc.create(Tag::Input);
			doc.append(wrap, input);
			ui!(patch doc, input =>
				<input class="pf-in" aria-label={label} spellcheck="false"
					on:input={move |doc: &mut Document, ev: &mut Event| draft(doc, prefs, ev.current, index)}/>
			);
			doc.set_input_value(input, &value);
		} else {
			let area_root = doc.mount_component::<TextArea>(
				wrap,
				TextArea::default()
					.value(value)
					.label(label)
					.spellcheck(index != 3)
					.submit_policy(SubmitPolicy::Never),
			);
			let area_input = doc
				.component_state::<TextArea>(area_root)
				.expect("mounted textarea")
				.area();
			doc.add_class(area_input.input, "pf-area");
			doc.on_action::<TextAreaAction>(area_root, move |doc, TextAreaAction::Input(value)| {
				draft_value(doc, prefs, value, index);
				true
			});
		}
	}
	if let Some(error) = error {
		let err_el = doc.create(Tag::Div);
		doc.append(form, err_el);
		ui!(patch doc, err_el => <div class="tn-ct-error" role="alert">{error}</div>);
	}
	let acts = doc.create(Tag::Div);
	doc.append(form, acts);
	ui!(patch doc, acts =>
		<div class="tn-ct-acts">
			<button class="btn sm" on:click={move |doc: &mut Document, _| save(doc, prefs)}>{aiden_i18n::tr!("prefs.companion.save")}</button>
			<button class="btn quiet sm" on:click={move |doc: &mut Document, _| {
				super::with_model(doc, prefs, |m| m.companion.editor = None);
				kit::refresh(doc, prefs);
				crate::view::defer(doc, Aiden::render);
			}}>{aiden_i18n::tr!("prefs.companion.cancel")}</button>
		</div>
	);
}

/// Updates one unsaved field without rebuilding a focused input.
fn draft(doc: &mut Document, prefs: kit::Prefs, input: NodeId, index: usize) {
	let value = doc.input_value(input).to_owned();
	draft_value(doc, prefs, &value, index);
}

/// Updates a task draft from a field value.
fn draft_value(doc: &mut Document, prefs: kit::Prefs, value: &str, index: usize) {
	let value = value.to_owned();
	super::with_model(doc, prefs, |m| {
		let Some(e) = m.companion.editor.as_mut() else {
			return;
		};
		match index {
			0 => e.title = value,
			1 => e.when = value,
			2 => e.prompt = value,
			_ => e.check = value,
		}
	});
}

/// Validates and dry-runs the check before committing the editor.
fn save(doc: &mut Document, prefs: kit::Prefs) {
	let Some((id, edit)) = super::with_model(doc, prefs, |m| {
		let e = m.companion.editor.as_ref()?;
		let optional = |s: &str| (!s.trim().is_empty()).then(|| s.to_owned());
		Some((e.id, TaskEdit {
			title:  e.title.clone(),
			when:   e.when.clone(),
			prompt: optional(&e.prompt),
			check:  optional(&e.check),
		}))
	}) else {
		return;
	};
	crate::view::defer(doc, move |app| {
		let result = tasks::edit(app, id, edit);
		super::with_model(&mut app.ui, prefs, |m| match result {
			Ok(()) => m.companion.editor = None,
			Err(error) => {
				if let Some(e) = m.companion.editor.as_mut() {
					e.error = Some(error);
				}
			},
		});
		super::refresh(app);
		app.render();
	});
}

/// `settings` without what the page's text fields change as they are typed:
/// that never rebuilds the page (the field would lose focus).
pub fn discrete(settings: &CompanionSettings) -> CompanionSettings {
	CompanionSettings { model: String::new(), voice: String::new(), ..settings.clone() }
}

/// Opens Companion's memory folder: this machine's (seeded first, so it is never
/// empty) in the system file manager, a hosted Companion's in the Files pane on
/// her host (the host seeded it).
fn open_memory(app: &mut Aiden) {
	use super::super::companion;

	if companion::thinks_here(app) {
		#[cfg(native)]
		open_local_memory(app);
	} else {
		match companion::memory(app) {
			Some(dir) => super::super::files::open_dir(app, &dir),
			None => aiden_kit::toast_level(
				&mut app.ui,
				aiden_kit::ToastLevel::Info,
				&aiden_i18n::tr!("prefs.companion.companion_s_memory_is_not_open_yet"),
				&aiden_i18n::tr!("prefs.companion.she_opens_on_her_host_first"),
			),
		}
	}
}

/// Opens this machine's memory folder, seeded first so it is never empty.
#[cfg(native)]
fn open_local_memory(app: &mut Aiden) {
	let Some(dir) = super::super::companion::workspace() else {
		return;
	};
	let seeded = aiden_companion::memory::Workspace::new(dir.clone()).ensure();
	match seeded {
		Ok(()) => app.system.open_path(&dir),
		Err(e) => aiden_kit::toast_level(
			&mut app.ui,
			aiden_kit::ToastLevel::Error,
			&aiden_i18n::tr!("prefs.companion.could_not_open_companion_s_memory"),
			&e.to_string(),
		),
	}
}
