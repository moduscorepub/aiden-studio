//! RBC Coding Harness (`harness` / compatible agent CLI), as Aiden Studio's own
//! subsystems invoke it: managed Artifactory binary or login-shell executable,
//! automatically hydrated with RBC LLM Gateway, RBC Engineering KB, and
//! enterprise policy environment variables.

pub(crate) mod worktree;

use crate::managed::{OMP, Root};

/// System note appended to agent invocations launched inside Aiden Studio.
pub const SYSTEM_NOTE: &str =
	"You are running inside RBC Aiden Studio (Aiden Code), a sovereign GPU-native multi-persona \
	 workstation governed by RBC Enterprise Policy and AIDLCx. The `aiden` CLI controls the \
	 workspace (`aiden policy --json` inspects active MDM, gateway, egress, and legal-entity \
	 ring-fence policy; `aiden ls` lists sessions, tabs and blocks; `aiden split BLOCK right -- \
	 COMMAND` opens a block beside one; `aiden open FILE` shows a file in a block; `aiden run`, \
	 `aiden send` and `aiden capture` drive and read other blocks; `aiden docs search QUERY` \
	 searches offline Aiden Studio documentation). Respect legal-entity ring-fences, Zero \
	 Invention on Disk, and HUMAN_TURN AIDLCx gates.";

/// Extracts the semantic version from `harness --version` or `omp --version`
/// (`harness/1.1.0`, `aiden-harness/1.1.0`, `omp/18.8.6`).
pub fn version_in(out: &[u8]) -> Option<String> {
	String::from_utf8_lossy(out)
		.split_whitespace()
		.find_map(|word| {
			word.strip_prefix("harness/")
				.or_else(|| word.strip_prefix("aiden-harness/"))
				.or_else(|| word.strip_prefix("omp/"))
		})
		.filter(|version| crate::managed::plain(version))
		.map(str::to_owned)
}

/// Applies RBC enterprise gateway, Knowledge Base, Artifactory, and ring-fence
/// environment variables to a spawned Coding Harness / Companion process.
fn hydrate_enterprise_env(mut cmd: std::process::Command) -> std::process::Command {
	for (key, value) in crate::policy::current().gateway_env() {
		if std::env::var_os(&key).is_none() {
			cmd.env(key, value);
		}
	}
	cmd
}

/// Resolves the Coding Harness command for Aiden Studio subsystems (Aiden
/// Companion, git AI help, compute handoffs, and managed agent panes).
pub fn command() -> Option<std::process::Command> {
	if let Some(over) = std::env::var_os("AIDEN_HARNESS_BIN").filter(|p| !p.is_empty()) {
		return Some(hydrate_enterprise_env(aiden_login::omp::command_at(over.as_ref())));
	}
	let cmd = match Root::locate(&OMP)
		.map(|root| root.current().to_path_buf())
		.filter(|bin| bin.is_file())
	{
		Some(own) => Some(aiden_login::omp::command_at(&own)),
		None => aiden_login::omp::command(),
	};
	cmd.map(hydrate_enterprise_env)
}

/// Resolves the Coding Harness command for Aiden Companion (desktop windows and
/// daemon-hosted companions): checks `$AIDEN_COMPANION_HARNESS`,
/// `$AIDEN_COMPANION_OMP`, then [`command`].
pub fn companion_command() -> Result<std::process::Command, String> {
	for var in ["AIDEN_COMPANION_HARNESS", "AIDEN_COMPANION_OMP"] {
		if let Some(program) = std::env::var_os(var).filter(|p| !p.is_empty()) {
			return Ok(hydrate_enterprise_env(aiden_login::omp::command_at(program.as_ref())));
		}
	}
	command().ok_or_else(|| {
		aiden_i18n::tr!("cli.omp.omp_not_found_companion_runs_on_omp").into_owned()
	})
}

/// [`companion_command`] for daemon-hosted Aiden Companions serving attached
/// desktop or browser observer sessions.
#[cfg(hosts)]
pub fn hosted_companion_command() -> Result<std::process::Command, String> {
	companion_command().map_err(|_| {
		aiden_i18n::tr!(
			"cli.omp.omp_not_found_on_companion_runs_on",
			value_1 = aiden_i18n::Arg::display(&(crate::daemon::identity::hostname())),
		)
	})
}
