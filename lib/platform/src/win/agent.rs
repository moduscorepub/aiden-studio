//! Windows login agents ([`crate::agent`]): a value `<label>` under
//! `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` holding the command
//! line, which Explorer runs at each login. Task Manager's Startup apps page
//! turns one off through a value of the same name under `StartupApproved`.
//! A login command ([`crate::register_login_command`]) is the same value,
//! named and filled in at run time rather than from an [`Agent`].

use std::path::Path;

use windows_sys::Win32::System::Registry::REG_BINARY;

use super::associations::{Raw, delete_value, executable, quote, read, shell_path, text, write};
use crate::{Agent, AgentError, HostError, app_identity};

/// Where per-user login commands live (under `HKEY_CURRENT_USER`).
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Where Task Manager marks them turned on or off.
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

/// `agent`'s value name.
fn label(agent: &Agent) -> String {
	agent.label(&app_identity().id)
}

/// A registry failure as an agent error, logged.
fn failed(error: HostError) -> AgentError {
	let message = error.to_string();
	tracing::warn!("{message}");
	AgentError::Failed(message)
}

/// The command line running `exe` with `args`: the executable quoted, each
/// argument quoted only when it must be.
fn command_line(exe: &str, args: &[&str]) -> String {
	let mut line = quote(exe);
	for arg in args {
		line.push(' ');
		if arg.is_empty() || arg.contains([' ', '\t', '\n', '"']) {
			line.push_str(&quote(arg));
		} else {
			line.push_str(arg);
		}
	}
	line
}

/// The words of `line` as the program it starts reads them (the rules of
/// `CommandLineToArgvW` and Rust's standard library): first the program,
/// up to the closing quote when quoted, else to the first space or tab;
/// then the arguments, separated by spaces and tabs, where quotes group
/// (`""` within them is a quote), `\"` is a quote, and backslashes before a
/// quote are halved (taken literally anywhere else). [`command_line`]
/// undone; none for a blank line.
fn words(line: &str) -> Vec<String> {
	let mut chars = line.trim_start_matches([' ', '\t']).chars().peekable();
	if chars.peek().is_none() {
		return Vec::new();
	}
	let program: String = if chars.next_if_eq(&'"').is_some() {
		chars.by_ref().take_while(|&c| c != '"').collect()
	} else {
		chars
			.by_ref()
			.take_while(|&c| !matches!(c, ' ' | '\t'))
			.collect()
	};
	let mut words = vec![program];
	loop {
		while chars.next_if(|&c| matches!(c, ' ' | '\t')).is_some() {}
		if chars.peek().is_none() {
			return words;
		}
		let mut word = String::new();
		let mut quoted = false;
		while let Some(c) = chars.next() {
			match c {
				' ' | '\t' if !quoted => break,
				'\\' => {
					let mut count = 1;
					while chars.next_if_eq(&'\\').is_some() {
						count += 1;
					}
					if chars.peek() == Some(&'"') {
						word.extend(std::iter::repeat_n('\\', count / 2));
						if count % 2 == 1 {
							chars.next();
							word.push('"');
						}
					} else {
						word.extend(std::iter::repeat_n('\\', count));
					}
				},
				'"' if quoted && chars.next_if_eq(&'"').is_some() => word.push('"'),
				'"' => quoted = !quoted,
				c => word.push(c),
			}
		}
		words.push(word);
	}
}

/// Whether a `StartupApproved` value turns its entry off: binary data whose
/// first byte is odd (`03 00 …`).
fn approval_off(raw: &Raw) -> bool {
	raw.kind == REG_BINARY && raw.bytes.first().is_some_and(|byte| byte & 1 == 1)
}

/// See [`crate::register_login_agent`].
pub fn register(agent: &Agent) -> Result<(), AgentError> {
	register_command(&label(agent), &executable().map_err(failed)?, agent.args)
}

/// See [`crate::register_login_command`].
pub fn register_command(label: &str, program: &Path, args: &[&str]) -> Result<(), AgentError> {
	let program = shell_path(program).map_err(failed)?;
	let program = program
		.to_str()
		.filter(|program| !program.contains('\0'))
		.ok_or_else(|| {
			failed(HostError::Failed(aiden_i18n::tr!(
				"association_error.unusable_executable_path",
				path = program.to_string_lossy()
			)))
		})?;
	if args.iter().any(|arg| arg.contains('\0')) {
		return Err(failed(HostError::Failed(
			aiden_i18n::tr!("association_error.nul_argument").into_owned(),
		)));
	}
	write(RUN, label, &Raw::sz(&command_line(program, args))).map_err(failed)?;
	delete_value(APPROVED, label).map_err(failed)?;
	tracing::info!(label, "login command registered");
	Ok(())
}

/// See [`crate::login_command`].
pub fn command(label: &str) -> Result<Option<Vec<String>>, AgentError> {
	Ok(read(RUN, label)
		.map_err(failed)?
		.map(|raw| words(&text(&raw))))
}

/// See [`crate::unregister_login_agent`].
pub fn unregister(agent: &Agent) -> Result<(), AgentError> {
	unregister_command(&label(agent))
}

/// See [`crate::unregister_login_command`].
pub fn unregister_command(label: &str) -> Result<(), AgentError> {
	delete_value(RUN, label).map_err(failed)?;
	delete_value(APPROVED, label).map_err(failed)?;
	tracing::info!(label, "login command unregistered");
	Ok(())
}

/// See [`crate::login_agent_registered`].
pub fn registered(agent: &Agent) -> Result<bool, AgentError> {
	let label = label(agent);
	if read(RUN, &label).map_err(failed)?.is_none() {
		return Ok(false);
	}
	Ok(!read(APPROVED, &label)
		.map_err(failed)?
		.is_some_and(|raw| approval_off(&raw)))
}

#[cfg(test)]
mod tests {
	use windows_sys::Win32::System::Registry::REG_SZ;

	use super::*;

	#[test]
	fn command_lines_quote_arguments_only_when_needed() {
		assert_eq!(
			command_line(r"C:\Program Files\Example\example.exe", &["daemon", "--login", "a b", ""]),
			r#""C:\Program Files\Example\example.exe" daemon --login "a b" """#
		);
	}

	#[test]
	fn command_lines_read_back_as_the_words_they_were_made_of() {
		let program = r"C:\Program Files\Example\example.exe";
		let args = [
			"remote",
			"serve",
			"--user",
			"--state-dir",
			r"C:\Users\a b\AppData\Roaming\example\",
			"",
			r#"say "hi" \"#,
			r"\\server\share\x",
		];
		let mut expected = vec![String::from(program)];
		expected.extend(args.iter().map(|arg| String::from(*arg)));
		assert_eq!(words(&command_line(program, &args)), expected);
		// Written by hand: an unquoted program, tabs, `""` within quotes.
		assert_eq!(words("  example.exe\tremote  \"a \"\"b\"\"\" c\\d"), [
			"example.exe",
			"remote",
			"a \"b\"",
			"c\\d"
		]);
		assert!(words(" \t").is_empty());
	}

	#[test]
	fn task_manager_turns_entries_off_with_an_odd_first_byte() {
		let binary = |bytes: &[u8]| Raw { kind: REG_BINARY, bytes: bytes.to_vec() };
		assert!(approval_off(&binary(&[3, 0, 0, 0])));
		assert!(!approval_off(&binary(&[2, 0, 0, 0])));
		assert!(!approval_off(&binary(&[])));
		assert!(!approval_off(&Raw { kind: REG_SZ, bytes: vec![3] }));
	}
}
