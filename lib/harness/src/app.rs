//! [`Harness`]: what an app tells the harness beyond its [`App`]: world
//! commands, help, goldens, shots and headless companions.

use std::{path::PathBuf, time::Duration};

use aiden_checkout::SourceCrate;
use aiden_window::{App, Pane, WindowOptions};

use crate::{Help, control, scenario::World};

/// Resolves the app crate directory used by named scenarios and fixtures.
///
/// `AIDEN_FIXTURE_ROOT` overrides the developer checkout root and should
/// contain the app's `goldens` directory. Point it at the app's crate;
/// plugin fixtures remain at `../aiden-extensions/fixtures` relative to that root.
/// Without it, a developer build finds its crate in the checkout at run time
/// ([`SourceCrate`]). Prefer [`fixture_root!`](crate::fixture_root!), which
/// passes no [`SourceCrate`] in shipping builds.
///
/// # Errors
/// Neither a nonempty runtime override nor the developer's crate directory is
/// available.
pub fn fixture_root(developer: Option<SourceCrate>) -> std::io::Result<PathBuf> {
	std::env::var_os("AIDEN_FIXTURE_ROOT")
		.filter(|root| !root.is_empty())
		.map(PathBuf::from)
		.or_else(|| developer.and_then(SourceCrate::dir))
		.ok_or_else(|| {
			std::io::Error::new(
				std::io::ErrorKind::NotFound,
				aiden_i18n::tr!("cli.fixture_root").into_owned(),
			)
		})
}

/// Resolves fixtures relative to the calling app's crate directory.
///
/// Honors `AIDEN_FIXTURE_ROOT` in every profile. Developer builds default
/// to the calling crate's directory, found at run time ([`SourceCrate`]);
/// `cfg(aiden_shipping)`, or aiden-harness without its default
/// `dev-fixtures` feature, drops that default and requires the override.
/// aiden-harness decides which when it compiles, so the caller's expansion
/// carries no cfg of its own. Returns [`std::io::Result<std::path::PathBuf>`].
#[macro_export]
macro_rules! fixture_root {
	() => {
		$crate::fixture_root($crate::__fixture_developer!())
	};
}

/// [`fixture_root!`]'s developer default: the calling crate's directory.
#[cfg(all(feature = "dev-fixtures", not(aiden_shipping)))]
#[doc(hidden)]
#[macro_export]
macro_rules! __fixture_developer {
	() => {
		::core::option::Option::Some($crate::SourceCrate {
			package: ::core::env!("CARGO_PKG_NAME"),
			source:  ::core::file!(),
		})
	};
}

/// [`fixture_root!`]'s developer default, left out: the override only.
#[cfg(not(all(feature = "dev-fixtures", not(aiden_shipping))))]
#[doc(hidden)]
#[macro_export]
macro_rules! __fixture_developer {
	() => {
		::core::option::Option::None
	};
}

/// How long a world command takes to settle before the next command runs.
///
/// Headless sessions hold app time still while a command waits for
/// background work, so how long the work takes in real time never shows in
/// a shot (a recording films the wait at its real pace instead); only waits
/// on the app's own clock let it run.
pub enum Settle<A> {
	/// `ms` of app time.
	After(f64),
	/// Until `done` holds, then `then` ms more of app time. `done` waits for
	/// background work (a worker's result, a program's output), in real time:
	/// app time stands still meanwhile, frames still drawn as results land. A
	/// condition that needs app time to pass is [`Settle::Await`].
	Until {
		/// The condition.
		done: fn(&A) -> bool,
		/// App time (ms) after it holds.
		then: f64,
	},
	/// Until `on` answers [`Awaiting::Nothing`], then `then` ms more of app
	/// time: app time stands still while it answers [`Awaiting::Work`] and
	/// runs a frame at a time while it answers [`Awaiting::Clock`].
	Await {
		/// What the command still waits for.
		on:   fn(&A) -> Awaiting,
		/// App time (ms) after it waits for nothing.
		then: f64,
	},
	/// Until `ready` holds, then the same command runs again (multi-step
	/// commands that need background results between steps); app time stands
	/// still meanwhile, as for [`Settle::Until`].
	Retry(fn(&A) -> bool),
}

/// What a [`Settle::Await`] condition still waits for.
///
/// A condition waiting for both answers [`Awaiting::Work`] until the work is
/// in: app time then runs only for what the app itself schedules, the same in
/// every run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Awaiting {
	/// Nothing: the command settled.
	Nothing,
	/// Background work, in real time: app time stands still.
	Work,
	/// The app's own clock (an animation or motion running out, a delay or
	/// debounce coming due): app time runs.
	Clock,
}

impl Awaiting {
	/// [`Awaiting::Work`] until `done`.
	pub const fn work(done: bool) -> Self {
		if done { Self::Nothing } else { Self::Work }
	}

	/// [`Awaiting::Clock`] until `done`.
	pub const fn clock(done: bool) -> Self {
		if done { Self::Nothing } else { Self::Clock }
	}
}

impl<A> Settle<A> {
	/// No settle time.
	pub const NONE: Self = Self::After(0.0);
}

/// A world command the app cannot run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandError {
	/// Not implemented (yet); scenario files skip it with a warning.
	Unsupported(&'static str),
	/// The command failed.
	Failed(String),
	/// The rest of the scenario does not apply (a precondition does not
	/// hold, such as a step that needs a chapter the document lacks): a
	/// scenario file stops there without failing.
	Stop(String),
}

impl std::fmt::Display for CommandError {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			Self::Unsupported(what) => {
				f.write_str(&aiden_i18n::tr!("session.unsupported", what = *what,))
			},
			Self::Failed(message) => f.write_str(message),
			Self::Stop(reason) => f.write_str(&aiden_i18n::tr!("session.stopped", reason = reason)),
		}
	}
}

impl std::error::Error for CommandError {}

/// A second document an app runs next to its main one (e.g. a popup), for
/// headless sessions; windows open their own and name them through
/// [`DocWindow::named`](aiden_window::DocWindow::named).
pub struct Companion {
	/// Name for the `target` command.
	pub name:    &'static str,
	/// The document.
	pub doc:     Box<dyn Pane>,
	/// Its window (viewport size, transparency).
	pub options: WindowOptions,
}

/// What the harness needs of an app beyond its [`App`]: its world commands,
/// help, goldens and shots, control sources and headless companions.
///
/// [`cli::run`](crate::cli::run) builds `shot`, `serve`, `ctl` and the
/// window's control endpoint from it. Implemented by
/// [`#[app]`](aiden_window::app) on the app's boot function when the app
/// uses the harness (`harness`, or any of its keys such as `world`).
pub trait Harness: App {
	/// What `<app> help` says about the app's own commands and environment;
	/// the harness adds the runtime's, and `help dev` every command set's
	/// forms ([`Commands::of`](crate::commands::Commands::of)).
	const HELP: Help = Help::NONE;
	/// The ways control lines reach the app's windows besides their
	/// endpoint (`#[app(control_sources = [SOURCE])]`; e.g. `<app> ctl` in
	/// one of its panes): a bare `<app> ctl` sends along the first whose
	/// route applies, else to the `serve` socket
	/// ([`Endpoint::socket`](crate::control::Endpoint::socket)). None by
	/// default.
	const CONTROL_SOURCES: &'static [control::Source] = &[];
	/// Goldens `shot` runs without scenario arguments (all when empty).
	const DEFAULT_SHOTS: &'static [&'static str] = &[];
	/// Appearances `shot` runs each scenario in without `--theme` (`true`:
	/// dark, shot names get `-dark`).
	const APPEARANCES: &'static [bool] = &[false];
	/// The longest a world command waits, in real time, for what its settle
	/// waits on ([`Settle::Until`], [`Settle::Await`], [`Settle::Retry`])
	/// before it fails.
	const TIMEOUT: Duration = Duration::from_secs(20);

	/// The app's world commands: its own words, which no other command set
	/// may claim ([`crate::commands`]); `#[app]` without `world` gives
	/// [`NoWorld`](crate::scenario::NoWorld).
	type World: World<App = Self>;

	/// Where scenario names resolve (`<dir>/<name>.txt`).
	///
	/// Generated implementations use [`fixture_root!`](crate::fixture_root!):
	/// `AIDEN_FIXTURE_ROOT` names the app crate directory, with the declared
	/// goldens directory beneath it. Developer builds default to the checkout;
	/// shipping builds require the override. Explicit scenario file/directory
	/// arguments bypass this lookup.
	///
	/// # Errors
	/// A declared fixture directory has no runtime root in a shipping build.
	fn goldens() -> std::io::Result<Option<PathBuf>> {
		Ok(None)
	}

	/// Documents headless sessions run next to this one.
	fn companions(&mut self) -> Vec<Companion> {
		Vec::new()
	}
}
