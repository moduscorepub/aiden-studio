//! omp, the oh-my-pi coding agent's command line, as Aiden's own programs
//! run it: the command (Aiden's when it manages omp, [`crate::managed`],
//! else the user's), its version and the worktrees it opens tabs in.

pub(crate) mod worktree;

use crate::managed::{OMP, Root};

/// What omp that Aiden starts for an agent hears of Aiden, its
/// `--append-system-prompt`: it runs inside Aiden, which the `aiden` command
/// line drives and documents. Companion has a system prompt of her own.
pub const SYSTEM_NOTE: &str =
	"You are running inside Aiden, a terminal multiplexer. The `aiden` command controls it from your \
	 shell: `aiden --help` lists its commands, `aiden COMMAND --help` explains one (`aiden ls` lists \
	 sessions, tabs and blocks; `aiden split BLOCK right -- COMMAND` opens a block beside one; \
	 `aiden open FILE` shows a file in a block; `aiden run`, `aiden send` and `aiden capture` type \
	 into and read other blocks). `aiden docs search QUERY` searches Aiden's documentation and `aiden \
	 docs PAGE` prints a page of it.";

/// The version in `omp --version`'s output (`omp/18.8.6`, maybe more
/// after it).
pub fn version_in(out: &[u8]) -> Option<String> {
	String::from_utf8_lossy(out)
		.split_whitespace()
		.find_map(|word| word.strip_prefix("omp/"))
		.filter(|version| crate::managed::plain(version))
		.map(str::to_owned)
}

/// The command that runs omp for Aiden's own programs.
///
/// The command starting the omp Aiden's own programs run (Companion, git's AI
/// help, cloud hand-offs, the agent list's omp): Aiden's once it is installed
/// ([`Root::current`]), as panes run it first ([`crate::managed::pane_path`]),
/// else the user's ([`aiden_login::omp::command`]); `None` when there is
/// neither. Aiden's needs no `PATH` entry, which a running Aiden on Windows
/// only sees after a restart, nor a link in the user's shells.
pub fn command() -> Option<std::process::Command> {
	match Root::locate(&OMP)
		.map(|root| root.current().to_path_buf())
		.filter(|omp| omp.is_file())
	{
		Some(own) => Some(aiden_login::omp::command_at(&own)),
		None => aiden_login::omp::command(),
	}
}

/// The omp command Companion runs on (desktop windows and the daemon's hosted
/// Carlys alike): `$AIDEN_COMPANION_OMP` (a development build, a test's stand-in),
/// else Aiden's or the user's omp ([`command`]).
pub fn companion_command() -> Result<std::process::Command, String> {
	match std::env::var_os("AIDEN_COMPANION_OMP").filter(|p| !p.is_empty()) {
		Some(program) => Ok(aiden_login::omp::command_at(program.as_ref())),
		None => command()
			.ok_or_else(|| aiden_i18n::tr!("cli.omp.omp_not_found_companion_runs_on_omp").into_owned()),
	}
}

/// [`companion_command`] for the Carlys the daemon hosts for other devices'
/// windows (a phone, a browser tab).
///
/// A missing omp is named as this machine's, which the window asking runs
/// nothing of, as git's AI help on a host says it.
#[cfg(hosts)]
pub fn hosted_companion_command() -> Result<std::process::Command, String> {
	companion_command().map_err(|_| {
		aiden_i18n::tr!(
			"cli.omp.omp_not_found_on_companion_runs_on",
			value_1 = aiden_i18n::Arg::display(&(crate::daemon::identity::hostname())),
		)
	})
}
