//! Running another program in place of `aiden`, for the commands that hand
//! the pane over to one: `aiden acp` (a typed agent CLI its chat can't take
//! over, omp when a chat switches to it) and `aiden plain`.

use std::process::{Command, ExitCode};

/// `cli` as a shell without Aiden's wrappers would run it: found on `PATH`
/// and, on Unix, called `cli` (`argv[0]`).
///
/// # Errors
///
/// Exit code 127, said on standard error, when `PATH` has no `cli`.
pub fn command(cli: &str) -> Result<Command, ExitCode> {
	let path = std::env::var_os("PATH").unwrap_or_default();
	let Some(program) = aiden_os::path::which(cli, &path, None) else {
		aiden_trace::errln!(
			"{}",
			aiden_i18n::tr!(
				"cli.exec.aiden_command_not_found",
				cli = aiden_i18n::Arg::display(&cli),
			)
		);
		return Err(ExitCode::from(127));
	};
	let mut command = Command::new(program);
	#[cfg(unix)]
	std::os::unix::process::CommandExt::arg0(&mut command, cli);
	Ok(command)
}

/// Runs `command` in place of this process (`name` is what errors call it);
/// returns only when it cannot start (126).
#[cfg(unix)]
pub fn replace(command: &mut Command, name: &str) -> ExitCode {
	use std::os::unix::process::CommandExt as _;
	aiden_trace::flush();
	let error = command.exec();
	aiden_trace::errln!("aiden: {name}: {error}");
	ExitCode::from(126)
}

/// Runs `command` with this process's console and exits with its code
/// (`name` is what errors call it): Windows has no `exec`. Returns only when
/// it cannot start (126).
#[cfg(not(unix))]
pub fn replace(command: &mut Command, name: &str) -> ExitCode {
	match command.status() {
		Ok(status) => {
			aiden_trace::flush();
			std::process::exit(status.code().unwrap_or(1))
		},
		Err(error) => {
			aiden_trace::errln!("aiden: {name}: {error}");
			ExitCode::from(126)
		},
	}
}
