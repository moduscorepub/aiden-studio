//! Updating a remote host from the window.
//!
//! Settings › Hosts shows Update on a connected host whose Aiden is older than
//! this one, or on every host a development build could update
//! ([`Host::upgrade`](crate::session::hosts::Host::upgrade)), and so does the
//! palette's Update remote host… ([`super::Pick::Update`]).
//!
//! A service updates over its link ([`HostUpdate`]), signed in to Aiden or
//! not: the host downloads and installs the newest build of its target (a
//! user's own service the one this machine resolved, the system service the
//! one it fetches itself) and its service starts again as it.
//! The host's row says how the download goes, a toast how it ended, and
//! once the link reconnects to the new build the button goes. A service
//! from before it updated over the link gets a tab on the host running
//! `aiden remote update` (with `sudo`, which asks for the password, for the
//! system service).

use std::collections::HashMap;

use aiden_i18n::tr;
use aiden_kit::ToastLevel;

use super::Aiden;
use crate::{
	daemon::remote::{HostUpdate, UpdateEvent, Upgrade},
	session::hosts::{HostId, HostState},
};

/// What a host's update shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
	/// Under way: what the host is doing.
	Running(String),
	/// The host installed Aiden `version`; its service is starting again as
	/// it (until its link says so, the host offers no update).
	Installed(String),
	/// Why it failed (Update tries again).
	Failed(String),
}

/// An update the window follows.
struct Run {
	/// The engine (`None`: staged by a scenario, or ended).
	engine: Option<HostUpdate>,
	/// What it shows.
	status: Status,
}

/// The updates the window follows, by host.
#[derive(Default)]
pub struct Updates(HashMap<HostId, Run>);

/// What host `id`'s update shows, if one is under way or ended in a way
/// still worth saying (an install, until the host's link says it runs it).
pub fn status(app: &Aiden, id: HostId) -> Option<Status> {
	let status = &app.hosts.updates.0.get(&id)?.status;
	if let Status::Installed(version) = status {
		let host = app.session.host(id)?;
		host.service()?.older_than(version).then(|| status.clone())
	} else {
		Some(status.clone())
	}
}

/// How host `id` is updated now: it is connected, runs an older Aiden (any
/// Aiden, to a development build), and no update of it is under way or
/// waiting on its service to start again.
pub fn offered(app: &Aiden, id: HostId) -> Option<Upgrade> {
	let host = app
		.session
		.host(id)
		.filter(|h| h.link.state == HostState::Connected)?;
	let upgrade = host.upgrade()?;
	match status(app, id) {
		Some(Status::Running(_) | Status::Installed(_)) => None,
		Some(Status::Failed(_)) | None => Some(upgrade),
	}
}

/// Whether some host is offered an update (the palette lists Update remote
/// host… then).
pub fn any(app: &Aiden) -> bool {
	app.session
		.hosts()
		.iter()
		.any(|h| offered(app, h.id).is_some())
}

/// Updates host `id` unasked, as its own Update automatically setting says.
///
/// `auto_update` is each machine's own: a host without a window of its own
/// updates when a window reaches it, when it runs an older Aiden whose
/// service updates over the link. Otherwise its Update button stays the
/// way (a service from before it updated over the link takes a tab there).
/// A development build, which can't tell an older Aiden from a newer one,
/// updates no host unasked.
pub fn auto(app: &mut Aiden, id: HostId) {
	let over_link = offered(app, id).is_some_and(|upgrade| upgrade.command().is_none());
	if crate::release().is_some() && over_link {
		tracing::info!(host = id, "remote host updates itself: updating it");
		start(app, id);
	}
}

/// Updates host `id` the way its service takes it: over the link, else in
/// a tab there running `aiden remote update`.
pub fn start(app: &mut Aiden, id: HostId) {
	let Some(host) = app.session.host(id) else {
		return;
	};
	let (Some(upgrade), Some(service), Some(spec)) =
		(offered(app, id), host.service(), app.session.host_spec(id))
	else {
		return;
	};
	if let Some(command) = upgrade.command() {
		tracing::info!(host = id, command, "remote host update opened in a tab there");
		super::super::prefs::close(app);
		app.session.open_on(id, command.to_owned());
		app.render();
		super::super::stage::focus_grid(app);
		return;
	}
	let wake = app.service_wake(crate::view::services::Capability::Hosts);
	let status = Status::Running(tr!("blocks.hosts.finding_the_newest_build").into_owned());
	let run = match HostUpdate::start(spec, service.target, wake) {
		Ok(engine) => Run { engine: Some(engine), status },
		Err(error) => {
			tracing::warn!(error = %error, "cannot start remote host update");
			Run { engine: None, status: Status::Failed(error.to_string()) }
		},
	};
	app.hosts.updates.0.insert(id, run);
	app.render();
}

/// Takes the running updates' news (called on wakes).
pub fn poll(app: &mut Aiden) {
	let news: Vec<(HostId, Vec<UpdateEvent>)> = app
		.hosts
		.updates
		.0
		.iter()
		.filter_map(|(&id, run)| Some((id, run.engine.as_ref()?.poll())))
		.filter(|(_, events)| !events.is_empty())
		.collect();
	for (id, events) in news {
		apply(app, id, events);
	}
}

/// Applies host `id`'s update `events` in order: the download moves its
/// row on, the end says so in a toast too.
pub fn apply(app: &mut Aiden, id: HostId, events: Vec<UpdateEvent>) {
	let name = app.session.host(id).map_or_default(|h| h.name.clone());
	for event in events {
		let status = match event {
			UpdateEvent::Downloading { build, downloaded, size } => {
				Some(Status::Running(downloading(&build, downloaded, size)))
			},
			UpdateEvent::Installed(build) => {
				aiden_kit::toast(
					&mut app.ui,
					&tr!(
						"blocks.hosts.updated_name_to_aiden_build",
						name = aiden_i18n::Arg::display(&name),
						build = aiden_i18n::Arg::display(&build)
					),
					&tr!("blocks.hosts.its_service_starts_again_as_the_new_build_your"),
				);
				let version = build.split(' ').next().unwrap_or_default().to_owned();
				Some(Status::Installed(version))
			},
			UpdateEvent::Current(build) => {
				aiden_kit::toast(
					&mut app.ui,
					&tr!("blocks.hosts.name_is_up_to_date", name = aiden_i18n::Arg::display(&name)),
					&tr!(
						"blocks.hosts.it_runs_aiden_build_the_newest_build",
						build = aiden_i18n::Arg::display(&build)
					),
				);
				None
			},
			UpdateEvent::Failed(why) => {
				aiden_kit::toast_level(
					&mut app.ui,
					ToastLevel::Error,
					&tr!("blocks.hosts.could_not_update_name", name = aiden_i18n::Arg::display(&name)),
					&why,
				);
				Some(Status::Failed(why))
			},
		};
		let ended = !matches!(status, Some(Status::Running(_)));
		match status {
			Some(status) => {
				let run = app
					.hosts
					.updates
					.0
					.entry(id)
					.or_insert(Run { engine: None, status: status.clone() });
				run.status = status;
				if ended {
					run.engine = None;
				}
			},
			None => {
				app.hosts.updates.0.remove(&id);
			},
		}
	}
	app.render();
}

/// The row's line while the host downloads `build`.
fn downloading(build: &str, downloaded: u64, size: u64) -> String {
	if downloaded == 0 || size == 0 {
		return tr!(
			"blocks.hosts.downloading_aiden_build_there",
			build = aiden_i18n::Arg::display(&build)
		);
	}
	#[expect(clippy::cast_precision_loss, reason = "sizes in MB for people")]
	let (done, total) = (downloaded as f64 / 1e6, size as f64 / 1e6);
	tr!(
		"blocks.hosts.downloading_aiden_build_there_done_of_total_mb",
		build = aiden_i18n::Arg::display(&build),
		done = format!("{done:.1}"),
		total = format!("{total:.1}")
	)
}

/// What the row says under the host's name for `status`.
pub fn describe(status: &Status) -> String {
	match status {
		Status::Running(note) => note.clone(),
		Status::Installed(version) => {
			tr!(
				"blocks.hosts.installed_aiden_version_its_service_is_starting_again",
				version = aiden_i18n::Arg::display(&version)
			)
		},
		Status::Failed(why) => {
			tr!("blocks.hosts.update_failed_why", why = aiden_i18n::Arg::display(&why))
		},
	}
}
