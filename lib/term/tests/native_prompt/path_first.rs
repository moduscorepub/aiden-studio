//! `AIDEN_PATH_PREPEND`: whatever `PATH` a shell's startup files build, the
//! directories the terminal names are first on it, each once, when the user
//! gets the prompt, and the variable never reaches a program the shell runs.

use std::{
	path::{Path, PathBuf},
	thread,
	time::{Duration, Instant},
};

use aiden_term::{
	Config, PATH_PREPEND_ENV, Prompt, ShellIntegration, SpawnOptions, Tee, Terminal,
};

use crate::support::{Home, PATIENCE, reading, run, screen_text, wait_until, which};

/// A shell to try: its program, arguments, the startup file (below its home)
/// and the line there that rebuilds `PATH` with `first` last; `asks_first`
/// when its line editor drops what was typed before it asks where the cursor
/// is (`PSReadLine`, see [`reading`]).
struct Shell {
	program:    PathBuf,
	args:       &'static [&'static str],
	file:       &'static str,
	line:       fn(&str) -> String,
	asks_first: bool,
}

/// Pumps `term`, adding what it wrote to `raw`, until `check` holds; false
/// once [`PATIENCE`] has passed.
fn wait_raw(
	term: &mut Terminal,
	raw: &mut Vec<u8>,
	mut check: impl FnMut(&Terminal, &[u8]) -> bool,
) -> bool {
	let deadline = Instant::now() + PATIENCE;
	loop {
		let mut tee = Tee { raw: Some(std::mem::take(raw)), ..Tee::default() };
		term.pump_tee(&mut tee);
		*raw = tee.raw.unwrap_or_default();
		if check(term, raw) {
			return true;
		}
		if Instant::now() >= deadline {
			return false;
		}
		thread::sleep(Duration::from_millis(20));
	}
}

/// The shells installed here.
fn shells() -> Vec<Shell> {
	let mut shells = Vec::new();
	if Path::new("/bin/zsh").exists() {
		shells.push(Shell {
			program:    PathBuf::from("/bin/zsh"),
			args:       &["-i"],
			file:       ".zshrc",
			line:       |first| format!("export PATH=\"/usr/bin:/bin:{first}\"\n"),
			asks_first: false,
		});
	}
	if let Some(program) = which("bash") {
		shells.push(Shell {
			program,
			args: &[],
			file: ".bashrc",
			line: |first| format!("export PATH=\"/usr/bin:/bin:{first}\"\n"),
			asks_first: false,
		});
	}
	if let Some(program) = which("fish") {
		shells.push(Shell {
			program,
			args: &["-i"],
			file: ".config/fish/config.fish",
			line: |first| format!("set -gx PATH /usr/bin /bin '{first}'\n"),
			asks_first: false,
		});
	}
	// reedline asks where the cursor is before it reads, as PSReadLine does.
	if let Some(program) = which("nu") {
		shells.push(Shell {
			program,
			args: &["-l"],
			file: ".config/nushell/config.nu",
			line: |first| format!("$env.PATH = ['/usr/bin' '/bin' r#'{first}'#]\n"),
			asks_first: true,
		});
	}
	if let Some(program) = which("pwsh") {
		shells.push(Shell {
			program,
			args: &["-NoLogo"],
			file: ".config/powershell/Microsoft.PowerShell_profile.ps1",
			line: |first| format!("$env:PATH = '/usr/bin:/bin:{first}'\n"),
			asks_first: true,
		});
	}
	shells
}

#[test]
fn the_prepended_directories_are_first_once_the_startup_files_have_run() {
	for shell in shells() {
		let name = shell.program.to_string_lossy().replace('/', "_");
		let home = Home::new(&format!("path-first-{name}"));
		// A space on the way: every shell has to keep the entry whole.
		let first = home.dir.join("omp bin").to_string_lossy().into_owned();
		home.write(shell.file, &(shell.line)(&first));
		let mut base = home.env();
		base.retain(|(key, _)| key != "PATH");
		base.push(("PATH".to_owned(), format!("{first}:/usr/bin:/bin")));
		base.push(("ZDOTDIR".to_owned(), home.dir.to_string_lossy().into_owned()));
		base.push(("BASH_SILENCE_DEPRECATION_WARNING".to_owned(), "1".to_owned()));
		let env = [(PATH_PREPEND_ENV.to_owned(), first.clone())];
		let program = shell.program.to_string_lossy();
		let mut term = Terminal::spawn_with(
			SpawnOptions {
				program:           &program,
				args:              shell.args,
				launcher:          &[],
				cwd:               &home.dir,
				cols:              240,
				rows:              24,
				config:            Config::default(),
				shell_integration: ShellIntegration::Enabled,
				base_env:          Some(&base),
				env:               &env,
				resume:            false,
			},
			aiden_thread::Wake::Noop,
		)
		.expect("spawn shell");
		// PowerShell marks its prompt before PSReadLine reads: a line typed
		// in between loses its Enter. Type once it reads.
		let mut raw = Vec::new();
		let prompted = wait_raw(&mut term, &mut raw, |term, raw| {
			(0..term.screen().rows()).any(|row| term.screen().prompt_mark(row) == Prompt::Start)
				&& (!shell.asks_first || reading(raw))
		});
		assert!(prompted, "{program}: {}", screen_text(&term));
		// What a program the shell runs sees; `END` only once it ran (the
		// typed line never spells it).
		run(
			&mut term,
			"/usr/bin/env | /usr/bin/grep -e ^PATH= -e ^AIDEN_PATH; /usr/bin/printf 'E%sD\\n' N",
		);
		let done = wait_until(&mut term, PATIENCE, |term| {
			screen_text(term)
				.lines()
				.any(|line| line.trim_end() == "END")
		});
		let text = screen_text(&term);
		assert!(done, "{program}: {text}");
		let path = format!("PATH={first}:/usr/bin:/bin");
		assert!(text.lines().any(|line| line.trim_end() == path), "{program}: {text}");
		assert!(!text.contains(&format!("{PATH_PREPEND_ENV}=")), "{program}: {text}");
	}
}
