//! Hyprland's part in a restart ([`super::relaunch`]): a window on a
//! special workspace (a scratchpad, a drop-down console) comes back there.
//!
//! Hyprland maps a new window onto the workspace in view, and a special
//! workspace takes windows only from its rules: Omarchy's drop-down console
//! (`Super` + `` ` ``) holds the program its exec rule started there. The Aiden
//! a restart starts would open on the workspace the user was on, no longer
//! the console. So a restart of windows that all sit on one special
//! workspace ([`special_workspace`], asked while they are open) has Hyprland
//! start the new Aiden with an exec rule for it ([`exec_on`]): the first
//! window that Aiden opens within the rule's minute (the restart's first
//! window) maps there, without showing the workspace; Hyprland drops the
//! rule once a window took it. Hyprland starts programs in its own
//! environment: the command
//! sets what Aiden's own start would have set (the restart's markers, the
//! settings directory and daemon socket it was started with) and the folder.
//!
//! Both speak Hyprland's request socket,
//! `$XDG_RUNTIME_DIR/hypr/$HYPRLAND_INSTANCE_SIGNATURE/.socket.sock`
//! (`/tmp/hypr/…` before Hyprland 0.40), as `hyprctl` does.

use std::{
	ffi::{OsStr, OsString},
	io::{self, Read as _, Write as _},
	os::unix::net::UnixStream,
	path::{Path, PathBuf},
	process::Command,
	time::Duration,
};

use serde::Deserialize;

/// How long Hyprland gets to answer a request: it answers from its main
/// loop at once, and the window waits for the first one as it quits.
const ANSWER: Duration = Duration::from_millis(300);

/// The special workspace every open window of process `pid` is on, when
/// it runs under Hyprland and they share one; `None` when they don't, none
/// is open, or Hyprland doesn't answer.
pub(super) fn special_workspace(pid: u32) -> Option<String> {
	let clients = ask("j/clients")
		.inspect_err(|error| tracing::debug!(%error, "cannot ask Hyprland for its windows"))
		.ok()?;
	special_workspace_in(&clients, pid)
}

/// [`special_workspace`] among `clients`, Hyprland's `j/clients` answer.
fn special_workspace_in(clients: &str, pid: u32) -> Option<String> {
	#[derive(Deserialize)]
	struct Client {
		pid:       i64,
		mapped:    Option<bool>,
		workspace: Workspace,
	}
	/// Special workspaces have negative ids.
	#[derive(Deserialize, PartialEq, Eq)]
	struct Workspace {
		id:   i64,
		name: String,
	}

	let clients: Vec<Client> = serde_json::from_str(clients).ok()?;
	let mut ours = clients
		.into_iter()
		.filter(|client| client.mapped != Some(false) && client.pid == i64::from(pid))
		.map(|client| client.workspace);
	let first = ours.next()?;
	(first.id < 0 && ours.all(|workspace| workspace == first)).then_some(first.name)
}

/// Has Hyprland run `command` (its program, arguments, the environment
/// variables it sets and its folder; `kept`: variables of this process to
/// pass on as they are) with an exec rule placing its first window on
/// `workspace`, without showing that.
///
/// # Errors
/// Hyprland can't be reached or refused, or a word of the command is not
/// UTF-8.
pub(super) fn exec_on(workspace: &str, command: &Command, kept: &[&str]) -> io::Result<()> {
	let kept: Vec<(OsString, OsString)> = kept
		.iter()
		.filter_map(|name| Some((OsString::from(name), std::env::var_os(name)?)))
		.collect();
	let line = exec_line(command, &kept)?;
	let reply = ask(&format!("/dispatch exec [workspace {workspace} silent] {line}"))?;
	if reply.trim() == "ok" {
		Ok(())
	} else {
		Err(io::Error::other(format!("Hyprland refused to start Aiden: {}", reply.trim())))
	}
}

/// The shell line running `command` from Hyprland, with the variables
/// `kept` it doesn't set itself ([`exec_on`]).
fn exec_line(command: &Command, kept: &[(OsString, OsString)]) -> io::Result<String> {
	let mut line = String::new();
	if let Some(dir) = command.get_current_dir() {
		line.push_str("cd ");
		line.push_str(&quote(dir.as_os_str())?);
		line.push_str(" && ");
	}
	line.push_str("exec env");
	let set: Vec<(&OsStr, &OsStr)> = command
		.get_envs()
		.filter_map(|(name, value)| Some((name, value?)))
		.collect();
	let unset = kept
		.iter()
		.filter(|(name, _)| !set.iter().any(|(var, _)| *var == name.as_os_str()))
		.map(|(name, value)| (name.as_os_str(), value.as_os_str()));
	for (name, value) in set.iter().copied().chain(unset) {
		let mut pair = name.to_owned();
		pair.push("=");
		pair.push(value);
		line.push(' ');
		line.push_str(&quote(&pair)?);
	}
	for word in std::iter::once(command.get_program()).chain(command.get_args()) {
		line.push(' ');
		line.push_str(&quote(word)?);
	}
	Ok(line)
}

/// `text` as one word of a POSIX shell line.
fn quote(text: &OsStr) -> io::Result<String> {
	let text = text.to_str().ok_or_else(|| {
		io::Error::new(io::ErrorKind::InvalidInput, format!("{}: not UTF-8", text.display()))
	})?;
	Ok(format!("'{}'", text.replace('\'', r"'\''")))
}

/// Hyprland's answer to `request`.
fn ask(request: &str) -> io::Result<String> {
	let socket = socket().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "not Hyprland"))?;
	let mut stream = UnixStream::connect(socket)?;
	stream.set_read_timeout(Some(ANSWER))?;
	stream.set_write_timeout(Some(ANSWER))?;
	stream.write_all(request.as_bytes())?;
	let mut reply = String::new();
	stream.read_to_string(&mut reply)?;
	Ok(reply)
}

/// The request socket of the Hyprland instance this process runs under.
fn socket() -> Option<PathBuf> {
	let instance = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
	let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(|dir| Path::new(&dir).join("hypr"));
	runtime
		.into_iter()
		.chain([PathBuf::from("/tmp/hypr")])
		.map(|dir| dir.join(&instance).join(".socket.sock"))
		.find(|path| path.exists())
}

#[cfg(test)]
mod tests {
	use super::*;

	fn client(pid: u32, id: i64, workspace: &str) -> String {
		format!(
			r#"{{"address":"0x1","mapped":true,"pid":{pid},"workspace":{{"id":{id},"name":"{workspace}"}},"class":"ca.rbc.aidenstudio"}}"#
		)
	}

	#[test]
	fn only_windows_sharing_one_special_workspace_come_back_there() {
		let scratchpad = format!(
			"[{},{},{}]",
			client(7, -98, "special:scratchpad"),
			client(9, 2, "2"),
			client(7, -98, "special:scratchpad"),
		);
		assert_eq!(special_workspace_in(&scratchpad, 7).as_deref(), Some("special:scratchpad"));
		// A regular workspace gets the new window where Hyprland puts it,
		// whatever its name.
		assert_eq!(special_workspace_in(&scratchpad, 9), None);
		let named = format!("[{}]", client(7, 4, "special-notes"));
		assert_eq!(special_workspace_in(&named, 7), None);
		// Windows spread over workspaces: no one rule places them all.
		let spread = format!("[{},{}]", client(7, -98, "special:scratchpad"), client(7, 3, "3"));
		assert_eq!(special_workspace_in(&spread, 7), None);
		// No window of this process open, or an answer it can't read.
		assert_eq!(special_workspace_in(&scratchpad, 8), None);
		assert_eq!(special_workspace_in("not json", 7), None);
	}

	#[test]
	fn hyprland_runs_the_restart_with_its_markers_folder_and_kept_variables() {
		let mut command = Command::new("/opt/My Apps/aiden");
		command
			.current_dir("/home/o'brien")
			.env("AIDEN_RESTARTED_FROM", "42")
			.env("AIDEN_RESTARTED_WINDOWS", ",3");
		let kept = [
			(OsString::from("AIDEN_CONFIG_DIR"), OsString::from("/home/o'brien/.aiden dev")),
			// Set by the command: its value wins.
			(OsString::from("AIDEN_RESTARTED_FROM"), OsString::from("1")),
		];
		assert_eq!(
			exec_line(&command, &kept).unwrap(),
			"cd '/home/o'\\''brien' && exec env 'AIDEN_RESTARTED_FROM=42' 'AIDEN_RESTARTED_WINDOWS=,3' \
			 'AIDEN_CONFIG_DIR=/home/o'\\''brien/.aiden dev' '/opt/My Apps/aiden'"
		);
	}
}
