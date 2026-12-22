//! The system prompt: who the model is at the prompt, where the user is,
//! where Aiden's own answers are ([`crate::docs`]) and how it hands every
//! turn back ([`crate::drive`]).

use std::{fmt::Write as _, path::Path};

/// What the model knows about the prompt the question was asked at.
#[derive(Clone, Copy, Debug)]
pub struct Context<'a> {
	/// The shell (`zsh`), when known.
	pub shell:  Option<&'a str>,
	/// The working directory.
	pub cwd:    &'a Path,
	/// The last command run at this prompt.
	pub last:   Option<&'a str>,
	/// The status it left.
	pub status: Option<i32>,
}

/// The system prompt for `context`.
pub fn system(context: &Context<'_>) -> String {
	let shell = context.shell.unwrap_or("shell");
	let mut prompt = format!(
		"You answer questions at a {shell} prompt in Aiden, a terminal. The user typed a line \
		 starting with `?` instead of a command: a question, or something they want done.\n\nWhere \
		 they are:\n- System: {os} ({arch})\n- Shell: {shell}\n- Working directory: {cwd}\n",
		os = os_name(),
		arch = std::env::consts::ARCH,
		cwd = context.cwd.display(),
	);
	if let Some(last) = context.last.filter(|last| !last.trim().is_empty()) {
		let _ = write!(prompt, "- Last command: `{}`", last.trim());
		if let Some(status) = context.status {
			let _ = write!(prompt, " (exit status {status})");
		}
		prompt.push('\n');
	}
	let _ = write!(
		prompt,
		"\nYou may look around with read, grep and glob; you cannot run anything. Look things up \
		 only when the answer depends on this machine or project, and stay quick: a look or two, \
		 not a search. What the user knows and you would have to hunt for (which port, which file, \
		 which branch), ask them.\n\nQuestions about Aiden itself (its settings, keys, tabs and \
		 panes, blocks, agents, remote hosts, phones, plugins, themes) and about its command line, \
		 `aiden` (`aiden ls`, `aiden open`, `aiden remote …`), are answered by Aiden's documentation: \
		 search it with `docs`, read the page a hit names, and propose the `aiden` command it gives, \
		 rather than looking for Aiden's docs in this directory.\n\nEnd every turn with exactly one \
		 `drive` call and write nothing outside it:\n- `propose` when a command does what they \
		 want: one {shell} command line for this directory, ready to run, with real values rather \
		 than placeholders, no comments. `text` says what it does in one short sentence. If they \
		 ask for a change, propose again.\n- `ask` when you can't go on without their answer: one \
		 short question.\n- `reply` for a question a command doesn't answer: three sentences at \
		 most.\n"
	);
	prompt
}

/// The system's name as people write it.
fn os_name() -> &'static str {
	match std::env::consts::OS {
		"macos" => "macOS",
		"linux" => "Linux",
		"windows" => "Windows",
		"freebsd" => "FreeBSD",
		other => other,
	}
}
