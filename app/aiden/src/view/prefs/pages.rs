//! The General, Terminal, Sessions and Advanced pages.

use aiden_i18n::tr;
use aiden_kit::{
	Select, SelectAction,
	prefs::{Steps, actions, choice, row, section, segmented, stack, stepper, switch, text},
};
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
use aiden_kit::{Switch, SwitchAction};
use aiden_ui::{Document, Modifiers, NodeId, Tag, ui};
use aiden_studio_icons::Icon;

#[cfg(native)]
use super::At;
use super::{AidenPrefsModel, kit};
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
use crate::{firstrun::Integration, settings::Renderer, view::hangs};
use crate::{
	profile,
	session::hosts,
	settings::{
		self, BrowserData, ConfirmClose, CrossSessionClick, FocusEdge, FrameRate, LinkClick,
		LinkTarget, Msaa, NewBlocks, Permission, SplitDir, TabDir,
	},
	view::{
		Aiden,
		commands::Command,
		keymap::{self, chord_label, command_label as key},
		picker,
	},
};

/// Modifier `pick` alone as this keyboard labels it (`⌘`, `Ctrl`).
fn modifier(pick: fn(&mut Modifiers) -> &mut bool) -> String {
	let mut mods = Modifiers::default();
	*pick(&mut mods) = true;
	keymap::modifier_label(mods)
}

/// The Shell setting's hint: what runs on this machine, and the login shell
/// an empty setting runs.
fn shell_hint() -> String {
	let program = profile::shell();
	let name = program.rsplit(['/', '\\']).next().unwrap_or(program);
	if name.is_empty() {
		aiden_i18n::tr!("prefs.pages.empty_runs_your_login_shell").into_owned()
	} else {
		aiden_i18n::tr!(
			"prefs.pages.empty_runs_your_login_shell_name",
			name = aiden_i18n::Arg::display(&(name))
		)
	}
}

/// The website data stores a new browser block may start in, in Settings'
/// order: the shared one, its repository's, its session's, then each
/// profile the user made. The Browser section's choices name them by
/// position.
fn data_choices(s: &settings::Settings) -> impl Iterator<Item = BrowserData> + '_ {
	[BrowserData::Shared, BrowserData::Repository, BrowserData::Session]
		.into_iter()
		.chain(s.browser_profiles.iter().cloned().map(BrowserData::Profile))
}

/// The Browser section: whether Open in default browser closes the block,
/// and (macOS and Linux) the website data store new browser blocks and the
/// pages agents open start in, and the profiles the user made, each deleted
/// (with its data) after asking ([`crate::view::ask::delete_profile`]).
fn browser(doc: &mut Document, prefs: kit::Prefs, model: &mut AidenPrefsModel) {
	let sec = section(doc, prefs, &aiden_i18n::tr!("prefs.pages.browser"));
	switch(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.close_after_opening_in_default_browser"),
		&aiden_i18n::tr!("prefs.pages.open_in_default_browser_also_closes"),
		|s| s.browser_close_on_open,
		|s, v| s.browser_close_on_open = v,
	);
	if !crate::view::webdata::STORES {
		return;
	}
	let profiles = model.settings.browser_profiles.clone();
	let (shared, repository, session, agents) = (
		aiden_i18n::tr!("prefs.pages.shared"),
		aiden_i18n::tr!("prefs.pages.per_repository"),
		aiden_i18n::tr!("prefs.pages.per_session"),
		aiden_i18n::tr!("prefs.pages.agents_own"),
	);
	let stores: Vec<&str> = [&*shared, &*repository, &*session]
		.into_iter()
		.chain(profiles.iter().map(String::as_str))
		.collect();
	let new_blocks: Vec<(usize, &str)> = stores.iter().copied().enumerate().collect();
	choice(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.website_data_for_new_browser_blocks"),
		&aiden_i18n::tr!("prefs.pages.where_a_new_block_keeps_its_cookies"),
		&new_blocks,
		|s| {
			data_choices(s)
				.position(|d| d == s.browser_data)
				.unwrap_or_default()
		},
		|s, at| {
			let data = data_choices(s).nth(at);
			if let Some(data) = data {
				s.browser_data = data;
			}
		},
	);
	// 0 is the agents' own store; the others are `new_blocks`' one later.
	let agent_pages: Vec<(usize, &str)> = std::iter::once(&*agents)
		.chain(stores.iter().copied())
		.enumerate()
		.collect();
	choice(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.website_data_for_agents_pages"),
		&aiden_i18n::tr!("prefs.pages.where_pages_agents_open_keep_their"),
		&agent_pages,
		|s| {
			s.browser_agent_data
				.as_ref()
				.and_then(|agent| data_choices(s).position(|d| d == *agent))
				.map_or(0, |at| at + 1)
		},
		|s, at| s.browser_agent_data = at.checked_sub(1).and_then(|at| data_choices(s).nth(at)),
	);
	let ctl = row(
		doc,
		prefs,
		sec,
		&aiden_i18n::tr!("prefs.pages.profiles"),
		&aiden_i18n::tr!("prefs.pages.stores_of_your_own_made_with_new"),
	);
	stack(doc, ctl);
	let list = aiden_kit::prefs::EditableList::mount(
		doc,
		ctl,
		profiles.len(),
		&aiden_i18n::tr!("prefs.pages.no_profiles_yet"),
	);
	doc.set_attr(list.root, "aria-label", aiden_i18n::tr!("prefs.pages.profiles"));
	for name in profiles {
		let (del, tip) = (name.clone(), name.clone());
		let title =
			aiden_i18n::tr!("prefs.pages.delete_name", name = aiden_i18n::Arg::display(&(name)));
		let row = list.row(doc, "pf-web-prof");
		ui!(patch doc, row =>
			<div class="pf-item pf-web-prof">
				<i:user/>
				<span class="pf-web-prof-t" title={tip}>{name}</span>
			</div>
		);
		aiden_kit::prefs::EditableList::action(
			doc,
			row,
			Icon::Trash,
			&title,
			&title,
			move |doc: &mut Document| {
				let del = del.clone();
				crate::view::defer(doc, move |app| crate::view::ask::delete_profile(app, &del));
			},
		);
	}
}

/// The interface language: follow the system, or choose an available locale.
fn language(doc: &mut Document, prefs: kit::Prefs, model: &AidenPrefsModel) {
	let sec = section(doc, prefs, &tr!("language.section"));
	let label = tr!("language.label");
	let ctl = row(doc, prefs, sec, &label, &tr!("language.hint"));
	let sel = Select::default()
		.label(label.into_owned())
		.options(picker::language_choices())
		.value(model.settings.language.clone())
		.mount_in(doc, ctl);
	doc.on_action::<SelectAction>(sel.root(), move |doc, SelectAction::Change(_)| {
		if let Some(pref) = sel.value(doc) {
			let next = pref.clone();
			super::with_model(doc, prefs, |m| m.settings.language = next);
			crate::view::defer(doc, move |app| app.set_language(pref));
		}
		true
	});
}

/// General: the interface language, shell, new tabs and splits, selection,
/// links, the browser (its website data on macOS and Linux), the Files
/// pane, saving, and (desktop) system integration and updates.
pub fn general(doc: &mut Document, prefs: kit::Prefs, model: &mut AidenPrefsModel) {
	language(doc, prefs, model);
	let sec = section(doc, prefs, &aiden_i18n::tr!("prefs.pages.tabs_and_splits"));
	text(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.shell"),
		&shell_hint(),
		profile::shell(),
		|s| s.shell.clone(),
		|s, v| s.shell = v,
	);
	segmented(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.new_tabs_and_splits_open"),
		&aiden_i18n::tr!(
			"prefs.pages.what_new_tab_and_split_start",
			new_tab = aiden_i18n::Arg::display(&(key(Command::NewTab, "cmd+t"))),
			split = aiden_i18n::Arg::display(&(key(Command::SplitRight, "cmd+d")))
		),
		&[
			(NewBlocks::Shell, &aiden_i18n::tr!("prefs.pages.shell")),
			(NewBlocks::Agent, &aiden_i18n::tr!("prefs.pages.agent")),
			(NewBlocks::Ask, &aiden_i18n::tr!("prefs.pages.ask_every_time")),
		],
		|s| s.new_blocks,
		|s, v| s.new_blocks = v,
	);
	segmented(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.place_new_blocks"),
		&aiden_i18n::tr!("prefs.pages.where_blocks_opened_beside_the_focused_one"),
		&[
			(SplitDir::Auto, &aiden_i18n::tr!("prefs.pages.where_they_fit")),
			(SplitDir::Right, &aiden_i18n::tr!("prefs.pages.right")),
			(SplitDir::Below, &aiden_i18n::tr!("prefs.pages.below")),
		],
		|s| s.new_splits,
		|s, v| s.new_splits = v,
	);
	segmented(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.new_tabs_start_in"),
		&aiden_i18n::tr!("prefs.pages.splits_start_in_the_directory_of_the"),
		&[
			(TabDir::Focused, &aiden_i18n::tr!("prefs.pages.current_directory")),
			(TabDir::Home, &aiden_i18n::tr!("prefs.pages.start_folder")),
		],
		|s| s.new_tabs,
		|s, v| s.new_tabs = v,
	);
	#[cfg(desktop)]
	start_folder(doc, prefs, model, sec);
	segmented(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.at_the_edge_of_a_tab"),
		&aiden_i18n::tr!("prefs.pages.what_moving_focus_past_a_tab_s"),
		&[
			(FocusEdge::Stop, &aiden_i18n::tr!("prefs.pages.stay")),
			(FocusEdge::Tab, &aiden_i18n::tr!("prefs.pages.next_tab")),
			(FocusEdge::Wrap, &aiden_i18n::tr!("prefs.pages.wrap_around")),
		],
		|s| s.focus_edge,
		|s, v| s.focus_edge = v,
	);
	switch(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.focus_follows_mouse"),
		&aiden_i18n::tr!("prefs.pages.moving_the_mouse_over_a_pane_focuses"),
		|s| s.focus_follows_mouse,
		|s, v| s.focus_follows_mouse = v,
	);

	let sec = section(doc, prefs, &aiden_i18n::tr!("prefs.pages.selection"));
	switch(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.copy_on_select"),
		&aiden_i18n::tr!("prefs.pages.finishing_a_selection_puts_it_on_the"),
		|s| s.copy_on_select,
		|s, v| s.copy_on_select = v,
	);
	#[cfg(target_os = "linux")]
	segmented(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.middle_click_paste"),
		&aiden_i18n::tr!("prefs.pages.pastes_the_text_last_selected_in_any"),
		&[
			(settings::MiddlePaste::Desktop, &aiden_i18n::tr!("prefs.pages.desktop")),
			(settings::MiddlePaste::On, &aiden_i18n::tr!("prefs.pages.on")),
			(settings::MiddlePaste::Off, &aiden_i18n::tr!("prefs.pages.off")),
		],
		|s| s.middle_paste,
		|s, v| s.middle_paste = v,
	);

	let command_click = aiden_i18n::tr!(
		"prefs.pages.modifier_click",
		modifier = aiden_i18n::Arg::display(&(modifier(|m| &mut m.primary)))
	);
	let sec = section(doc, prefs, &aiden_i18n::tr!("prefs.pages.links"));
	segmented(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.open_links_with"),
		&format!("{command_click} always opens a link; a drag still selects."),
		&[
			(LinkClick::Click, &aiden_i18n::tr!("prefs.pages.click")),
			(LinkClick::Command, &command_click),
		],
		|s| s.link_click,
		|s, v| s.link_click = v,
	);
	segmented(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.open_web_links_in"),
		&aiden_i18n::tr!(
			"prefs.pages.modifier_with_the_click_opens_the_other",
			modifier = aiden_i18n::Arg::display(&(modifier(|m| &mut m.alt)))
		),
		&[
			(LinkTarget::Aiden, &aiden_i18n::tr!("prefs.pages.aiden")),
			(LinkTarget::Browser, &aiden_i18n::tr!("prefs.pages.default_browser")),
		],
		|s| s.link_target,
		|s, v| s.link_target = v,
	);
	#[cfg(desktop)]
	switch(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.open_github_pages_in_aiden"),
		&aiden_i18n::tr!(
			"prefs.pages.github_pages_hint",
			modifier = aiden_i18n::Arg::display(&(modifier(|m| &mut m.alt)))
		),
		|s| s.github_links,
		|s, v| s.github_links = v,
	);
	browser(doc, prefs, model);
	#[cfg(target_os = "macos")]
	crate::view::webext::section(doc, prefs);

	#[cfg(any(target_os = "macos", target_os = "linux", windows))]
	system(doc, prefs, model);
	#[cfg(desktop)]
	crate::view::update::section(doc, prefs, model);
	#[cfg(desktop)]
	for tool in crate::managed::TOOLS {
		crate::view::managed::section(doc, prefs, tool);
	}
}

/// General › Tabs and splits › Start folder: this machine's folder for
/// windows, sessions and tabs with nothing to inherit
/// ([`settings::Settings::start_folder`]), a field with the path picker's
/// drop-down of folders; on the phone's stacked sheet, a text row pushing
/// its editor, which suggests folders ([`super::phone::suggest`]).
#[cfg(desktop)]
fn start_folder(doc: &mut Document, prefs: kit::Prefs, model: &mut AidenPrefsModel, sec: NodeId) {
	use crate::view::git::pathpick;

	let hint = aiden_i18n::tr!(
		"prefs.pages.where_new_windows_and_sessions_on_host",
		host = hosts::this_machine().as_ref()
	);
	if prefs.stacked(doc) {
		text(
			doc,
			prefs,
			model,
			sec,
			&aiden_i18n::tr!("prefs.pages.start_folder"),
			&hint,
			"~",
			|s| s.start_folder.clone(),
			|s, v| s.start_folder = v,
		);
		return;
	}
	let ctl = row(doc, prefs, sec, &aiden_i18n::tr!("prefs.pages.start_folder"), &hint);
	let at = super::remote::place_key(doc, prefs, model, ctl, "start_folder");
	let value = super::remote::settings(model, at).start_folder.clone();
	let remote_host = model.remote_host;
	// The strip's narrow sheet has no room beside the label.
	if !prefs.wide(doc) {
		stack(doc, ctl);
	}
	doc.add_class(ctl, "wide");
	crate::view::defer(doc, move |app| {
		if !app.ui.contains(ctl) {
			return;
		}
		// The host's folders, through its daemon, for a remote host's.
		let source = match (at, remote_host) {
			(At::Host, Some(host)) => app
				.session
				.files_client(host)
				.map_or_default(crate::browse::Source::Remote),
			_ => crate::browse::Source::Local,
		};
		let opts = pathpick::Opts {
			value: &value,
			placeholder: "~",
			kind: pathpick::Kind::Dir,
			inline: false,
			source,
			on_change: std::rc::Rc::new(move |app: &mut Aiden, text: &str| {
				super::with_model(&mut app.ui, prefs, |m| {
					text.clone_into(&mut super::remote::settings(m, at).start_folder);
				});
				aiden_kit::prefs::save_soon::<AidenPrefsModel>(&mut app.ui, app.prefs.kit, at);
			}),
		};
		let picker = pathpick::mount(app, ctl, &opts);
		app.prefs.git.pickers.push(picker);
	});
}

/// General › System: Aiden's integration with the system
/// ([`crate::firstrun`]), made or taken back as the switch flips. On
/// Windows it shows the registration itself: Aiden registers there only
/// when asked.
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
fn system(doc: &mut Document, prefs: kit::Prefs, model: &AidenPrefsModel) {
	let (label, hint) = crate::firstrun::integration_switch();
	let sec = section(doc, prefs, &aiden_i18n::tr!("prefs.pages.system"));
	let ctl = row(doc, prefs, sec, &label, &hint);
	#[cfg(windows)]
	let on = model.windows_registered;
	#[cfg(not(windows))]
	let on = model.settings.desktop_integration;
	system_switch(doc, ctl, &label, on, |app, on| {
		integrate(
			app,
			if on {
				Integration::Install
			} else {
				Integration::Remove
			},
		);
		true
	});
	#[cfg(target_os = "macos")]
	{
		let ctl = actions(
			doc,
			prefs,
			sec,
			&aiden_i18n::tr!("prefs.pages.macos_permissions"),
			&aiden_i18n::tr!("prefs.pages.what_aiden_and_the_programs_you_run"),
		);
		let command = Command::MacosPermissions;
		let btns = doc.create(Tag::Div);
		doc.append(ctl, btns);
		ui!(patch doc, btns =>
			<div class="pf-btns">
				<button class="btn sm" title={command.title()}
					on:click={move |doc: &mut Document, _| crate::view::defer(doc, move |app| command.run(app))}><i:shield/>{aiden_i18n::tr!("prefs.pages.set_up")}</button>
			</div>
		);
	}
}

/// A switch in row slot `ctl` for what the system holds rather than a
/// setting: `on` as read now; a click has `flip` turn it on or off, and
/// when that says it could not, the switch goes back. Returns the switch.
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
fn system_switch(
	doc: &mut Document,
	ctl: NodeId,
	label: &str,
	on: bool,
	flip: fn(&mut Aiden, bool) -> bool,
) -> NodeId {
	let label = label.to_owned();
	let sw =
		doc.mount_component::<Switch>(ctl, Switch::default().checked(on).aria_label(label.clone()));
	doc.on_action::<SwitchAction>(sw, move |doc, &SwitchAction::Changed(now)| {
		let label = label.clone();
		crate::view::defer(doc, move |app| {
			if !flip(app, now) {
				app.ui
					.patch_component::<Switch>(sw, Switch::default().checked(!now).aria_label(label));
			}
		});
		true
	});
	sw
}

/// The hint shown under Sessions › Daemon › Start at login for `read`.
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
fn login_hint(read: &Result<bool, aiden_platform::AgentError>) -> std::borrow::Cow<'static, str> {
	use aiden_platform::AgentError;
	match read {
		Err(AgentError::Unavailable) => {
			aiden_i18n::tr!("prefs.pages.needs_aiden_installed_as_an_app_this")
		},
		Err(AgentError::Disabled) => {
			aiden_i18n::tr!("prefs.pages.aiden_s_background_items_are_off_in")
		},
		Ok(_) | Err(AgentError::Failed(_)) => {
			aiden_i18n::tr!("prefs.pages.the_daemon_starts_when_you_log_in")
		},
	}
}

/// Applies a [`aiden_platform::login_agent_registered`] reading to the Start
/// at login row's switch and hint text.
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
fn apply_login_status(
	doc: &mut Document,
	sw: NodeId,
	ctl: NodeId,
	label: &str,
	read: &Result<bool, aiden_platform::AgentError>,
) {
	use aiden_platform::AgentError;
	if let Err(AgentError::Failed(error)) = read {
		tracing::warn!(error = %error, "cannot read whether Aiden starts at login");
	}
	doc.patch_component::<Switch>(
		sw,
		Switch::default()
			.checked(matches!(read, Ok(true)))
			.aria_label(label.to_owned()),
	);
	if matches!(read, Err(AgentError::Unavailable | AgentError::Disabled)) {
		doc.set_attr(sw, "disabled", "true");
	} else {
		doc.remove_attr(sw, "disabled");
	}
	let hint = login_hint(read);
	let hint_node = doc.parent(ctl).and_then(|row_root| {
		doc.children(row_root)
			.iter()
			.copied()
			.find(|&child| doc.has_class(child, "pf-lbl"))
			.and_then(|lbl| {
				doc.children(lbl)
					.iter()
					.copied()
					.find(|&sub| doc.has_class(sub, "h"))
			})
	});
	if let Some(hint_node) = hint_node {
		doc.set_text(hint_node, &hint);
	}
}

/// Sessions › Daemon › Start at login: whether the system runs
/// [`crate::daemon::LOGIN`] at login, read from the system off the UI thread
/// (macOS Service Management XPC can block for seconds) and changed off the
/// UI thread as the switch flips ([`start_at_login`]). A headless session
/// shows it off.
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
fn login(doc: &mut Document, prefs: kit::Prefs, model: &AidenPrefsModel, sec: NodeId) {
	let label = aiden_i18n::tr!("prefs.pages.start_at_login").into_owned();
	let default_hint = aiden_i18n::tr!("prefs.pages.the_daemon_starts_when_you_log_in");
	let ctl = row(doc, prefs, sec, &label, &default_hint);
	let sw = doc
		.mount_component::<Switch>(ctl, Switch::default().checked(false).aria_label(label.clone()));
	let label_change = label.clone();
	doc.on_action::<SwitchAction>(sw, move |doc, &SwitchAction::Changed(now)| {
		let label = label_change.clone();
		crate::view::defer(doc, move |app| {
			start_at_login(app, sw, label, now);
		});
		true
	});
	if model.ephemeral {
		return;
	}
	doc.set_attr(sw, "disabled", "true");
	let (tx, rx) = flume::bounded(1);
	let wake = doc.receive(sw, rx, move |doc, read| {
		apply_login_status(doc, sw, ctl, &label, &read);
	});
	if let Err(error) = aiden_thread::blocking::run(aiden_thread::Qos::User, move || {
		let read = aiden_platform::login_agent_registered(&crate::daemon::LOGIN);
		if tx.send(read).is_ok() {
			wake.wake();
		}
	}) {
		tracing::warn!(%error, "could not query start at login status");
		doc.remove_attr(sw, "disabled");
	}
}

/// Has the system start the daemon at login ([`crate::daemon::LOGIN`]) or
/// stop doing so on a blocking worker, reverting the switch and showing a
/// toast if it failed. A headless session changes nothing on the system.
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
fn start_at_login(app: &mut Aiden, sw: NodeId, label: String, on: bool) {
	if app.session.ephemeral() {
		return;
	}
	if app.ui.contains(sw) {
		app.ui.set_attr(sw, "disabled", "true");
	}
	let (tx, rx) = flume::bounded(1);
	let shown = label.clone();
	let wake = app
		.ui
		.receive(sw, rx, move |doc, done: Result<(), aiden_platform::AgentError>| {
			doc.remove_attr(sw, "disabled");
			let Err(error) = done else {
				tracing::info!(on, "start at login changed");
				return;
			};
			tracing::warn!(on, error = %error, "cannot change whether Aiden starts at login");
			doc.patch_component::<Switch>(
				sw,
				Switch::default().checked(!on).aria_label(shown.clone()),
			);
			let title = if on {
				aiden_i18n::tr!("prefs.pages.could_not_start_aiden_at_login")
			} else {
				aiden_i18n::tr!("prefs.pages.could_not_stop_starting_aiden_at_login")
			};
			aiden_kit::toast_level(doc, aiden_kit::ToastLevel::Error, &title, &error.to_string());
		});
	if let Err(error) = aiden_thread::blocking::run(aiden_thread::Qos::User, move || {
		let done = if on {
			aiden_platform::register_login_agent(&crate::daemon::LOGIN)
		} else {
			aiden_platform::unregister_login_agent(&crate::daemon::LOGIN)
		};
		if tx.send(done).is_ok() {
			wake.wake();
		}
	}) {
		tracing::warn!(on, %error, "could not spawn start at login worker");
		if app.ui.contains(sw) {
			app.ui.remove_attr(sw, "disabled");
			app.ui
				.patch_component::<Switch>(sw, Switch::default().checked(!on).aria_label(label));
		}
	}
}

/// What General › System's switch does: it sets
/// [`settings::Settings::desktop_integration`] (launches ask it) and
/// integrates; a headless session changes nothing on the system.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn integrate(app: &mut Aiden, how: Integration) {
	let on = how == Integration::Install;
	super::with_model(&mut app.ui, app.prefs.kit, |m| {
		m.settings.desktop_integration = on;
	});
	app.session.settings.desktop_integration = on;
	aiden_kit::prefs::save_with::<AidenPrefsModel>(&mut app.ui, app.prefs.kit, At::Client);
	if !app.session.ephemeral() {
		crate::firstrun::integrate(how);
	}
}

/// What General › System's switch does: it changes the registration itself
/// (no setting: the switch shows the registration, so a rebuild must not
/// read it before the worker is done); a headless session changes nothing.
#[cfg(windows)]
fn integrate(app: &Aiden, how: Integration) {
	if !app.session.ephemeral() {
		crate::firstrun::integrate(how);
	}
}

/// Terminal: scrolling, native program surfaces, command output and
/// completion, the native prompt and its style, what programs may do and
/// what pasting confirms, and the built-in profile.
pub fn terminal(doc: &mut Document, prefs: kit::Prefs, model: &mut AidenPrefsModel) {
	let sec = section(doc, prefs, &aiden_i18n::tr!("prefs.pages.scrolling"));
	switch(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.smooth_scrolling"),
		&aiden_i18n::tr!("prefs.pages.ease_mouse_wheel_steps_in_terminals_files"),
		|s| s.smooth_scroll,
		|s, v| s.smooth_scroll = v,
	);
	switch(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.elastic_overscroll"),
		&aiden_i18n::tr!("prefs.pages.stretch_and_spring_back_when_scrolling_past"),
		|s| s.overscroll,
		|s, v| s.overscroll = v,
	);
	segmented(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.scrollbar"),
		&aiden_i18n::tr!("prefs.pages.when_terminals_show_their_draggable_scrollbar_automatic"),
		&[
			(settings::Scrollbar::Auto, &aiden_i18n::tr!("prefs.pages.automatic")),
			(settings::Scrollbar::Always, &aiden_i18n::tr!("prefs.pages.always")),
			(settings::Scrollbar::Never, &aiden_i18n::tr!("prefs.pages.never")),
		],
		|s| s.scrollbar,
		|s, v| s.scrollbar = v,
	);
	// Only macOS and Linux trackpads report three fingers moving.
	if cfg!(any(target_os = "macos", target_os = "linux")) {
		switch(
			doc,
			prefs,
			model,
			sec,
			&aiden_i18n::tr!("prefs.pages.three_finger_swipes"),
			&aiden_i18n::tr!("prefs.pages.swipe_down_with_three_fingers_on_the"),
			|s| s.three_finger_swipes,
			|s, v| s.three_finger_swipes = v,
		);
	}
	switch(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.pinch_zoom"),
		&aiden_i18n::tr!("prefs.pages.pinch_zoom_hint"),
		|s| s.pinch_zoom,
		|s, v| s.pinch_zoom = v,
	);
	stepper(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.scroll_speed"),
		&aiden_i18n::tr!("prefs.pages.how_far_the_mouse_wheel_and_trackpad"),
		|s| i64::from(s.scroll_speed),
		|s, v| s.scroll_speed = u16::try_from(v).unwrap_or(100),
		Steps::new(
			i64::from(settings::SCROLL_SPEED_RANGE.0),
			i64::from(settings::SCROLL_SPEED_RANGE.1),
			25,
		)
		.unit(aiden_i18n::tr!("prefs.units.percent")),
	);
	stepper(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.scrollback"),
		&aiden_i18n::tr!("prefs.pages.lines_each_terminal_keeps_compressed_in_memory"),
		|s| i64::try_from(s.scrollback_lines).unwrap_or(i64::MAX),
		|s, v| s.scrollback_lines = usize::try_from(v).unwrap_or(profile::SCROLLBACK_LINES),
		Steps::new(1_000, 10_000_000, 10_000).unit(aiden_i18n::tr!("prefs.units.lines")),
	);

	let sec = section(doc, prefs, &aiden_i18n::tr!("prefs.pages.programs"));
	switch(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.native_program_surfaces"),
		&aiden_i18n::tr!("prefs.pages.programs_that_speak_the_aiden_surface_protocol"),
		|s| s.native_surfaces,
		|s, v| s.native_surfaces = v,
	);
	switch(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.native_command_output"),
		&aiden_i18n::tr!("prefs.pages.show_recognized_commands_git_ls_cargo_docker"),
		|s| s.command_lenses,
		|s, v| s.command_lenses = v,
	);
	stepper(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.fold_output_longer_than"),
		&aiden_i18n::tr!("prefs.pages.a_command_s_longer_output_folds_to"),
		|s| i64::from(s.fold_output_lines),
		|s, v| s.fold_output_lines = u32::try_from(v).unwrap_or(profile::FOLD_OUTPUT_LINES),
		Steps::new(0, 10_000_000, 10_000)
			.unit(aiden_i18n::tr!("prefs.units.lines"))
			.zero(aiden_i18n::tr!("prefs.zero.never")),
	);
	switch(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.native_completion"),
		&aiden_i18n::tr!("prefs.pages.show_tab_completions_in_a_native_popover"),
		|s| s.native_completion,
		|s, v| s.native_completion = v,
	);
	// The Ctrl key: `primary` on PCs (`composer::pc_command`).
	let undo = chord_label(if model.settings.keyboard().is_pc() {
		"cmd+z"
	} else {
		"ctrl+z"
	});
	switch(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.native_composer_editing"),
		&format!(
			"Select with {} and the arrows or by dragging in omp's composer, then type over it, {}, \
			 {} or {}; {undo} undoes instead of suspending omp. Off, or in Vim mode, every key goes \
			 to the program.",
			modifier(|m| &mut m.shift),
			chord_label("cmd+x"),
			chord_label("cmd+c"),
			chord_label("cmd+a")
		),
		|s| s.native_editing,
		|s, v| s.native_editing = v,
	);
	switch(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.autocorrect_in_chat"),
		&aiden_i18n::tr!("prefs.pages.the_keyboard_corrects_words_and_suggests_the"),
		|s| s.chat_autocorrect,
		|s, v| s.chat_autocorrect = v,
	);

	let sec = section(doc, prefs, &aiden_i18n::tr!("prefs.pages.prompt"));
	switch(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.native_prompt"),
		&aiden_i18n::tr!("prefs.pages.aiden_draws_the_shell_s_prompt_line"),
		|s| s.native_prompt,
		|s, v| s.native_prompt = v,
	);
	super::prompt::build(doc, prefs, model, sec);
	super::segments::build(doc, prefs, model, sec);
	super::prompt::build_collapse(doc, prefs, model, sec);
	security(doc, prefs, model);

	let sec = section(doc, prefs, &aiden_i18n::tr!("prefs.pages.built_in"));
	let faces = profile::FONT_FAMILY.replace('"', "");
	let facts = [
		(aiden_i18n::tr!("prefs.pages.fonts_after_yours"), faces),
		(
			aiden_i18n::tr!("prefs.pages.row_height"),
			aiden_i18n::tr!("prefs.pages.the_font_s_own_line_height_then").into_owned(),
		),
		(
			aiden_i18n::tr!("prefs.pages.bold_text"),
			String::from(if profile::GRID.bold_is_bright {
				aiden_i18n::tr!("prefs.pages.bright_colors")
			} else {
				aiden_i18n::tr!("prefs.pages.same_colors")
			}),
		),
		(std::borrow::Cow::Borrowed("TERM_PROGRAM"), String::from("aiden")),
	];
	let dl = doc.create(Tag::Dl);
	doc.append(sec, dl);
	ui!(patch doc, dl => <dl class="pf-dl tn-pf-facts"/>);
	for (k, v) in facts {
		let dt = doc.create(Tag::Dt);
		doc.append(dl, dt);
		ui!(patch doc, dt => <dt>{k}</dt>);
		let dd = doc.create(Tag::Dd);
		doc.append(dl, dd);
		ui!(patch doc, dd => <dd>{v}</dd>);
	}
}

/// Terminal › Security and Pasting: what programs may do with the
/// clipboard, links and notifications, and what pasting confirms (kitty's
/// `clipboard_control`, `allow_hyperlinks`, `filter_notification` and
/// `paste_actions`).
fn security(doc: &mut Document, prefs: kit::Prefs, model: &mut AidenPrefsModel) {
	let choices =
		[(Permission::Allow, "Allow"), (Permission::Ask, "Ask"), (Permission::Deny, "Never")];
	let sec = section(doc, prefs, &aiden_i18n::tr!("prefs.pages.security"));
	segmented(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.programs_copy_to_the_clipboard"),
		&aiden_i18n::tr!("prefs.pages.vim_tmux_and_programs_over_ssh_copy"),
		&choices,
		|s| s.clipboard_write,
		|s, v| s.clipboard_write = v,
	);
	segmented(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.program_links"),
		&aiden_i18n::tr!("prefs.pages.osc_8_links_whose_text_need_not"),
		&choices,
		|s| s.hyperlinks,
		|s, v| s.hyperlinks = v,
	);
	switch(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.program_notifications"),
		&aiden_i18n::tr!("prefs.pages.programs_alerts_osc_9_99_and_777"),
		|s| s.notifications,
		|s, v| s.notifications = v,
	);

	let sec = section(doc, prefs, &aiden_i18n::tr!("prefs.pages.pasting"));
	switch(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.confirm_risky_pastes"),
		&aiden_i18n::tr!("prefs.pages.ask_before_pasting_control_codes_or_line"),
		|s| s.paste.confirm,
		|s, v| s.paste.confirm = v,
	);
	switch(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.sanitize_control_codes"),
		&aiden_i18n::tr!("prefs.pages.control_codes_paste_as_visible_symbols_without"),
		|s| s.paste.replace_dangerous_control_codes,
		|s, v| s.paste.replace_dangerous_control_codes = v,
	);
	switch(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.paste_line_breaks_without_enter"),
		&aiden_i18n::tr!("prefs.pages.into_a_program_that_would_run_each"),
		|s| s.paste.replace_newline,
		|s, v| s.paste.replace_newline = v,
	);
	switch(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.confirm_large_pastes"),
		&aiden_i18n::tr!("prefs.pages.confirm_large_pastes_hint", kb = crate::paste::LARGE / 1024),
		|s| s.paste.confirm_if_large,
		|s, v| s.paste.confirm_if_large = v,
	);
	switch(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.quote_urls_at_the_prompt"),
		&aiden_i18n::tr!("prefs.pages.a_url_pasted_at_the_shell_prompt"),
		|s| s.paste.quote_urls_at_prompt,
		|s, v| s.paste.quote_urls_at_prompt = v,
	);
}

/// Sessions › Daemon's switch, named after where the system puts the icon.
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
fn tray_switch(doc: &mut Document, prefs: kit::Prefs, model: &mut AidenPrefsModel, sec: NodeId) {
	let (label, place) = if cfg!(target_os = "macos") {
		("prefs.pages.show_menu_bar", "prefs.pages.in_menu_bar")
	} else if cfg!(windows) {
		("prefs.pages.show_system_tray", "prefs.pages.in_system_tray")
	} else {
		("prefs.pages.show_system_tray", "prefs.pages.in_linux_tray")
	};
	switch(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!(label),
		&aiden_i18n::tr!("prefs.pages.tray_icon_hint", place = aiden_i18n::tr!(place)),
		|s| s.tray_icon,
		|s, v| s.tray_icon = v,
	);
}

/// Sessions: the daemon (whether it starts at login and shows its icon),
/// this window's sessions, launch.
pub fn sessions(doc: &mut Document, prefs: kit::Prefs, model: &mut AidenPrefsModel) {
	let sec = section(doc, prefs, &aiden_i18n::tr!("prefs.pages.daemon"));
	let (tone, icon, line) = if model.attached {
		("ok", Icon::Check, aiden_i18n::tr!("prefs.pages.running_sessions_outlive_this_window"))
	} else if model.ephemeral {
		("", Icon::Info, aiden_i18n::tr!("prefs.pages.off_in_headless_runs_programs_run_in"))
	} else {
		(
			"warn",
			Icon::Warn,
			aiden_i18n::tr!("prefs.pages.unavailable_programs_here_end_with_this_window"),
		)
	};
	let status = doc.create(Tag::Div);
	doc.append(sec, status);
	ui!(patch doc, status => <div class="pf-status"><i:{icon}/><span>{line}</span></div>);
	if !tone.is_empty() {
		doc.add_class(status, tone);
	}
	#[cfg(any(target_os = "macos", target_os = "linux", windows))]
	login(doc, prefs, model, sec);
	#[cfg(any(target_os = "macos", target_os = "linux", windows))]
	tray_switch(doc, prefs, model, sec);
	if let Some(socket) = crate::daemon::socket_path() {
		value(
			doc,
			prefs,
			sec,
			&aiden_i18n::tr!("prefs.pages.socket"),
			&aiden_i18n::tr!("prefs.pages.where_windows_and_aiden_whoami_in_a"),
			&socket.display().to_string(),
		);
	}

	let sec = section(doc, prefs, &aiden_i18n::tr!("prefs.pages.this_window"));
	let (sessions_count, tabs_count, blocks_count) = model.session_counts;
	let summary = aiden_i18n::tr!(
		"prefs.pages.window_summary",
		sessions = sessions_count,
		tabs = tabs_count,
		blocks = blocks_count
	);
	let ctl = actions(doc, prefs, sec, &aiden_i18n::tr!("prefs.pages.sessions"), &summary);
	let switch_btn = doc.create(Tag::Button);
	doc.append(ctl, switch_btn);
	ui!(patch doc, switch_btn =>
		<button class="btn sm" title={Command::SwitchSession.title()}
			on:click={|doc: &mut Document, _| crate::view::defer(doc, |app| Command::SwitchSession.run(app))}><i:layers/>{aiden_i18n::tr!("prefs.pages.switch_session")}</button>
	);
	segmented(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.clicking_another_session_s_tab"),
		&aiden_i18n::tr!(
			"prefs.pages.cross_session_click_hint",
			shortcut = aiden_i18n::Arg::display(&key(Command::SwitchSession, "ctrl+cmd+k"))
		),
		&[
			(CrossSessionClick::Switch, &aiden_i18n::tr!("prefs.pages.switch")),
			(CrossSessionClick::Stay, &aiden_i18n::tr!("prefs.pages.stay")),
		],
		|s| s.cross_session_click,
		|s, v| s.cross_session_click = v,
	);

	let sec = section(doc, prefs, &aiden_i18n::tr!("prefs.pages.at_launch"));
	switch(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.reconnect_to_remote_hosts"),
		&aiden_i18n::tr!(
			"prefs.pages.reconnect_hosts_hint",
			machine = hosts::this_machine().as_ref(),
		),
		|s| s.reconnect_hosts,
		|s, v| s.reconnect_hosts = v,
	);

	let sec = section(doc, prefs, &aiden_i18n::tr!("prefs.pages.closing"));
	segmented(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.confirm_before_closing"),
		&aiden_i18n::tr!("prefs.pages.closing_a_block_tab_or_session_ends"),
		&[
			(ConfirmClose::Never, &aiden_i18n::tr!("prefs.pages.never")),
			(ConfirmClose::RunningPrograms, &aiden_i18n::tr!("prefs.pages.running_programs")),
			(ConfirmClose::Always, &aiden_i18n::tr!("prefs.pages.always")),
		],
		|s| s.confirm_close,
		|s, v| s.confirm_close = v,
	);
	switch(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.close_empty_sessions"),
		&aiden_i18n::tr!("prefs.pages.a_session_closes_once_its_last_tab"),
		|s| s.close_empty_sessions,
		|s, v| s.close_empty_sessions = v,
	);
}

/// Advanced: rendering, `settings.json`, the configuration folder, omp's
/// folder.
pub fn advanced(doc: &mut Document, prefs: kit::Prefs, model: &mut AidenPrefsModel) {
	rendering(doc, prefs, model);

	let sec = section(doc, prefs, &aiden_i18n::tr!("prefs.pages.settings_file"));
	let ctl = actions(
		doc,
		prefs,
		sec,
		"settings.json",
		&aiden_i18n::tr!("prefs.pages.the_settings_changed_from_their_defaults_as"),
	);
	let btns = doc.create(Tag::Div);
	doc.append(ctl, btns);
	ui!(patch doc, btns =>
		<div class="pf-btns">
			<button class="btn sm" title={Command::OpenConfig.title()}
				on:click={|doc: &mut Document, _| crate::view::defer(doc, |app| Command::OpenConfig.run(app))}><i:open/>{aiden_i18n::tr!("prefs.pages.open_settings_json")}</button>
			<button class="btn sm" title={Command::ReloadConfig.title()}
				on:click={|doc: &mut Document, _| crate::view::defer(doc, |app| Command::ReloadConfig.run(app))}><i:rewind/>{aiden_i18n::tr!("prefs.pages.reload")}</button>
		</div>
	);
	if let Some(dir) = settings::config_dir() {
		value(
			doc,
			prefs,
			sec,
			&aiden_i18n::tr!("prefs.pages.configuration_folder"),
			&aiden_i18n::tr!("prefs.pages.settings_json_known_hosts_and_the_hosts"),
			&dir.display().to_string(),
		);
	}

	let sec = section(doc, prefs, &aiden_i18n::tr!("prefs.pages.diagnostics"));
	let ctl = actions(
		doc,
		prefs,
		sec,
		&aiden_i18n::tr!("prefs.pages.logs_and_app_state"),
		&aiden_i18n::tr!("prefs.pages.each_aiden_process_s_log_a_snapshot"),
	);
	let btns = doc.create(Tag::Div);
	doc.append(ctl, btns);
	ui!(patch doc, btns =>
		<div class="pf-btns">
			<button class="btn sm" title={Command::OpenLogs.title()}
				on:click={|doc: &mut Document, _| crate::view::defer(doc, |app| Command::OpenLogs.run(app))}><i:bug/>{aiden_i18n::tr!("prefs.pages.open_logs")}</button>
			<button class="btn sm" title={Command::OpenAppData.title()}
				on:click={|doc: &mut Document, _| crate::view::defer(doc, |app| Command::OpenAppData.run(app))}><i:database/>{aiden_i18n::tr!("prefs.pages.open_app_data")}</button>
		</div>
	);
	#[cfg(native)]
	if let Some(dir) = aiden_trace::log_dir() {
		value(
			doc,
			prefs,
			sec,
			&aiden_i18n::tr!("prefs.pages.logs_folder"),
			&aiden_i18n::tr!("prefs.pages.aiden_log_sets_what_the_logs_record"),
			&dir.display().to_string(),
		);
	}
	#[cfg(desktop)]
	switch(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.send_crash_reports"),
		&aiden_i18n::tr!("prefs.pages.when_aiden_crashes_send_the_error_recent"),
		|s| s.crash_reports,
		|s, v| s.crash_reports = v,
	);
	#[cfg(desktop)]
	switch(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.background_profiling"),
		&aiden_i18n::tr!("prefs.pages.background_profiling_detail"),
		|s| s.background_profiling,
		|s, v| s.background_profiling = v,
	);

	if let Some(dir) = crate::themes::folder() {
		value(
			doc,
			prefs,
			sec,
			&aiden_i18n::tr!("prefs.pages.themes_folder"),
			&aiden_i18n::tr!("prefs.pages.css_themes_here_name_css_each_built"),
			&dir.display().to_string(),
		);
	}

	#[cfg(native)]
	if let Some(dir) = crate::syntaxes::folder() {
		value(
			doc,
			prefs,
			sec,
			&aiden_i18n::tr!("prefs.pages.syntaxes_folder"),
			&aiden_i18n::tr!("prefs.pages.sublime_syntaxes_here_name_sublime_syntax_highlight"),
			&dir.display().to_string(),
		);
	}

	#[cfg(native)]
	omp_folder(doc, prefs, model, sec);
}

/// Advanced › omp folder ([`settings::Settings::omp_dir`]): a field with
/// the path picker's drop-down of folders, empty showing the folder omp's
/// environment selects. On Android, the shared storage access a folder
/// outside Aiden's own needs.
#[cfg(native)]
fn omp_folder(doc: &mut Document, prefs: kit::Prefs, model: &AidenPrefsModel, sec: NodeId) {
	use crate::view::git::pathpick;

	let value = model.settings.omp_dir.clone();
	let home = aiden_os::user::home();
	let automatic = crate::themes::Source::automatic();
	let placeholder = automatic
		.as_ref()
		.map_or_default(|s| pathpick::tilde(&s.dir, home.as_deref()));
	let profile = automatic
		.and_then(|s| s.profile)
		.map_or_default(|name| format!(" (omp profile {name})"));
	let android = if cfg!(target_os = "android") {
		" Termux's home is private to Termux: keep omp's folder in shared storage (/sdcard/omp), \
		 link ~/.omp/agent to it in Termux, name it here and allow all files access."
	} else {
		""
	};
	let hint = format!(
		"Where Aiden reads omp's theme choice (config.yml) and your themes in themes/, following \
		 them as they change. Empty uses the folder omp itself would{profile}.{android}"
	);
	let ctl = row(doc, prefs, sec, &aiden_i18n::tr!("prefs.pages.omp_folder"), &hint);
	if !prefs.wide(doc) {
		stack(doc, ctl);
	}
	doc.add_class(ctl, "wide");
	crate::view::defer(doc, move |app| {
		if !app.ui.contains(ctl) {
			return;
		}
		let opts = pathpick::Opts {
			value:       &value,
			placeholder: &placeholder,
			kind:        pathpick::Kind::Dir,
			inline:      false,
			source:      crate::browse::Source::Local,
			on_change:   std::rc::Rc::new(move |app: &mut Aiden, text: &str| {
				super::with_model(&mut app.ui, prefs, |m| {
					text.trim().clone_into(&mut m.settings.omp_dir);
				});
				aiden_kit::prefs::save_soon::<AidenPrefsModel>(&mut app.ui, app.prefs.kit, At::Client);
			}),
		};
		let picker = pathpick::mount(app, ctl, &opts);
		app.prefs.git.pickers.push(picker);
	});

	#[cfg(target_os = "android")]
	{
		let granted = aiden_platform::android::storage::all_files_access();
		let ctl = actions(
			doc,
			prefs,
			sec,
			&aiden_i18n::tr!("prefs.pages.all_files_access"),
			&aiden_i18n::tr!("prefs.pages.lets_aiden_read_an_omp_folder_in"),
		);
		if granted {
			let span = doc.create(Tag::Span);
			doc.append(ctl, span);
			ui!(patch doc, span => <span class="dim">{aiden_i18n::tr!("prefs.pages.allowed")}</span>);
		} else {
			let btns = doc.create(Tag::Div);
			doc.append(ctl, btns);
			ui!(patch doc, btns =>
				<div class="pf-btns">
					<button class="btn sm" on:click={|_: &mut Document, _| {
						aiden_platform::android::storage::request_all_files_access();
					}}><i:folder-open/>{aiden_i18n::tr!("prefs.pages.allow")}</button>
				</div>
			);
		}
	}
}

/// What "Drawing with" says when the CPU renderer was asked for but the
/// system has none: what to install on Linux.
#[cfg(target_os = "linux")]
fn cpu_missing_hint() -> std::borrow::Cow<'static, str> {
	aiden_i18n::tr!("prefs.pages.cpu_missing_linux")
}
/// What "Drawing with" says when the CPU renderer was asked for but the
/// system has none.
#[cfg(not(target_os = "linux"))]
fn cpu_missing_hint() -> std::borrow::Cow<'static, str> {
	aiden_i18n::tr!("prefs.pages.cpu_missing")
}

/// Rendering: what draws the windows from the next start (desktop; on
/// Android whether OpenGL ES does), the adapter the window draws with now
/// (warning when it fell back to a CPU
/// rasterizer, or when the CPU renderer asked for is missing) and the GPUs
/// that hung, then anti-aliasing, MSAA, frame rate, vsync and
/// frame queueing ([`settings::Settings::render_options`]), applied from the
/// next frame. Snapping text to pixels sits with the fonts
/// ([`super::appearance`]).
fn rendering(doc: &mut Document, prefs: kit::Prefs, model: &mut AidenPrefsModel) {
	let sec = section(doc, prefs, &aiden_i18n::tr!("prefs.pages.rendering"));
	#[cfg(any(target_os = "macos", target_os = "linux", windows))]
	renderer(doc, prefs, model, sec);
	#[cfg(target_os = "android")]
	switch(
		doc,
		prefs,
		model,
		sec,
		"OpenGL ES",
		&aiden_i18n::tr!("prefs.pages.draws_with_opengl_es_instead_of_vulkan"),
		|s| s.opengl,
		|s, v| s.opengl = v,
	);
	if let Some(gpu) = model.gpu.clone() {
		// The CPU renderer the Renderer setting chose is no fallback.
		let fallback = gpu.software && !gpu.cpu;
		if fallback {
			let status = doc.create(Tag::Div);
			doc.append(sec, status);
			ui!(patch doc, status =>
				<div class="pf-status warn"><i:warn/><span>{aiden_i18n::tr!("prefs.pages.software_rendering_no_usable_gpu_driver_so")}</span></div>
			);
		}
		if gpu.cpu_missing {
			let status = doc.create(Tag::Div);
			doc.append(sec, status);
			ui!(patch doc, status =>
				<div class="pf-status warn"><i:warn/><span>{aiden_i18n::tr!("prefs.pages.cpu_renderer_unavailable_no_software_renderer_is")}</span></div>
			);
		}
		let (hint, text) = if gpu.cpu_missing {
			(cpu_missing_hint(), gpu.to_string())
		} else if gpu.cpu {
			(
				aiden_i18n::tr!("prefs.pages.aiden_draws_on_the_cpu_glass_blurs"),
				format!("CPU renderer: {gpu}"),
			)
		} else if fallback {
			(aiden_i18n::tr!("prefs.pages.glass_blurs_and_animation_cost_cpu_time"), gpu.to_string())
		} else {
			(aiden_i18n::tr!("prefs.pages.the_gpu_and_graphics_api_the_window"), gpu.to_string())
		};
		value(doc, prefs, sec, &aiden_i18n::tr!("prefs.pages.drawing_with"), &hint, &text);
	}
	#[cfg(any(target_os = "macos", target_os = "linux", windows))]
	hung_gpus(doc, prefs, model, sec);
	switch(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.anti_aliasing"),
		&aiden_i18n::tr!("prefs.pages.smooth_edges_on_shapes_borders_and_strokes"),
		|s| s.antialias,
		|s, v| s.antialias = v,
	);
	let labels =
		std::array::from_fn::<_, { Msaa::ALL.len() }, _>(|i| Msaa::ALL[i].localized_label());
	let levels =
		std::array::from_fn::<_, { Msaa::ALL.len() }, _>(|i| (Msaa::ALL[i], labels[i].as_ref()));
	segmented(
		doc,
		prefs,
		model,
		sec,
		"MSAA",
		&aiden_i18n::tr!("prefs.pages.shades_every_edge_at_several_samples_per"),
		&levels,
		|s| s.msaa,
		|s, v| s.msaa = v,
	);
	let labels = std::array::from_fn::<_, { FrameRate::ALL.len() }, _>(|i| {
		FrameRate::ALL[i].localized_label()
	});
	let rates = std::array::from_fn::<_, { FrameRate::ALL.len() }, _>(|i| {
		(FrameRate::ALL[i], labels[i].as_ref())
	});
	segmented(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.frame_rate"),
		&aiden_i18n::tr!("prefs.pages.most_frames_a_second_aiden_draws_lower"),
		&rates,
		|s| s.frame_rate,
		|s, v| s.frame_rate = v,
	);
	// macOS windows present through surfaces the window server shows at its
	// own refresh: neither setting applies there.
	#[cfg(not(target_os = "macos"))]
	switch(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.vsync"),
		&aiden_i18n::tr!("prefs.pages.frames_wait_for_the_display_s_refresh"),
		|s| s.sync_to_display,
		|s, v| s.sync_to_display = v,
	);
	#[cfg(not(target_os = "macos"))]
	segmented(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.frames_queued"),
		&aiden_i18n::tr!("prefs.pages.frames_the_gpu_may_prepare_ahead_of"),
		&[(1, "1"), (2, "2"), (3, "3")],
		|s| s.frames_queued,
		|s, v| s.frames_queued = v,
	);
}

/// The Renderer choice (no CPU renderer on macOS), and once it changed, a
/// Restart button to apply it.
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
fn renderer(doc: &mut Document, prefs: kit::Prefs, model: &mut AidenPrefsModel, sec: NodeId) {
	segmented(
		doc,
		prefs,
		model,
		sec,
		&aiden_i18n::tr!("prefs.pages.renderer"),
		&aiden_i18n::tr!("prefs.pages.what_draws_aiden_s_windows_automatic_uses"),
		&[
			(Renderer::Auto, &aiden_i18n::tr!("prefs.pages.automatic")),
			(Renderer::Gpu, "GPU"),
			(Renderer::Integrated, &aiden_i18n::tr!("prefs.pages.integrated_gpu")),
			#[cfg(not(target_os = "macos"))]
			(Renderer::Cpu, "CPU"),
		],
		|s| s.renderer,
		|s, v| s.renderer = v,
	);
	if !model.restart_pending {
		return;
	}
	let ctl = actions(
		doc,
		prefs,
		sec,
		&aiden_i18n::tr!("prefs.pages.restart_to_switch_renderers"),
		&aiden_i18n::tr!("prefs.pages.aiden_draws_with_the_new_renderer_once"),
	);
	let btns = doc.create(Tag::Div);
	doc.append(ctl, btns);
	ui!(patch doc, btns =>
		<div class="pf-btns">
			<button class="btn sm" title={Command::RestartAiden.title()}
				on:click={|doc: &mut Document, _| crate::view::defer(doc, |app| Command::RestartAiden.run(app))}><i:repeat/>{aiden_i18n::tr!("prefs.pages.restart_aiden")}</button>
		</div>
	);
}

/// The GPUs that stopped responding while Aiden drew, with a button to
/// forget them ([`hangs`]).
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
fn hung_gpus(doc: &mut Document, prefs: kit::Prefs, model: &AidenPrefsModel, sec: NodeId) {
	let hung = &model.hung_gpus;
	if hung.is_empty() {
		return;
	}
	let them = if hung.len() == 1 { "it" } else { "them" };
	let hint = format!(
		"{} stopped responding while Aiden drew, so Automatic draws without {them}. Forget {them} to \
		 try again from the next start.",
		hung.join(", "),
	);
	let ctl = actions(
		doc,
		prefs,
		sec,
		&aiden_i18n::tr!("prefs.pages.graphics_cards_that_stopped_responding"),
		&hint,
	);
	let btns = doc.create(Tag::Div);
	doc.append(ctl, btns);
	ui!(patch doc, btns =>
		<div class="pf-btns">
			<button class="btn sm" title={aiden_i18n::tr!("prefs.pages.forget_the_graphics_cards_that_stopped_responding")}
				on:click={|doc: &mut Document, _| crate::view::defer(doc, hangs::forget)}><i:trash/>{aiden_i18n::tr!("prefs.pages.forget")}</button>
		</div>
	);
}

/// A stacked row showing `text`, selectable, with a Copy button.
fn value(doc: &mut Document, prefs: kit::Prefs, sec: NodeId, label: &str, hint: &str, text: &str) {
	let ctl = row(doc, prefs, sec, label, hint);
	stack(doc, ctl);
	let (copied, name) = (text.to_owned(), format!("Copy {}", label.to_lowercase()));
	let val = doc.create(Tag::Div);
	doc.append(ctl, val);
	ui!(patch doc, val =>
		<div class="tn-pf-val">
			<span title={text.to_owned()}>{text.to_owned()}</span>
			<button class="icon-btn" title={name.clone()} aria-label={name}
				on:click={move |doc: &mut Document, _| {
					let copied = copied.clone();
					crate::view::defer(doc, move |app| copy(app, &copied));
				}}><i:copy/></button>
		</div>
	);
}

/// Puts `text` on the clipboard and says so.
pub(super) fn copy(app: &mut Aiden, text: &str) {
	app.session.out.copy(text.to_owned());
	aiden_kit::toast(&mut app.ui, &aiden_i18n::tr!("prefs.pages.copied"), text);
	app.render();
}
