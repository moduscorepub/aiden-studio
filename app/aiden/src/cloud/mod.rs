//! Sends a tab to an E2B-compatible cloud machine and connects the window.
//!
//! [`tab`] gathers the tab (its checkouts, panes and splits); [`capture`]
//! bundles git objects; [`provider`] resolves credentials and templates;
//! [`job`] ends its omp panes, packs, starts, boots, connects, uploads and
//! applies the checkouts and conversations ([`manifest`]). [`apply`] runs on
//! the machine, [`machines`] persists adopted machines and the tabs they
//! hold, and [`keeper`] keeps connected machines alive. [`environment`]
//! defines shared environment data. [`back`] returns a recorded cloud tab,
//! downloading [`pack`]'s checkout bundles and conversations and reopening
//! its saved splits locally; diverged checkouts land in sibling worktrees.
//! [`discover`] has omp draft a project's environment on a fresh machine.

use std::{
	path::{Path, PathBuf},
	process::ExitCode,
};

pub mod apply;
pub mod back;
mod build;
pub mod capture;
pub mod discover;
mod env_store;
pub mod environment;
pub mod environments;
pub mod github;
pub mod job;
pub mod keeper;
pub mod machines;
pub mod manifest;
pub mod pack;
pub mod provider;
pub mod tab;

/// Where jobs land under the daemon user's home, followed by the sandbox id.
pub const JOB_DIR: &str = ".cache/aiden/cloud";
/// The manifest's file name.
pub const MANIFEST: &str = "manifest.json";
/// The bundle's file name where [`capture`] writes it (each checkout's job
/// file is [`bundle_name`]).
pub const BUNDLE: &str = "cloud.bundle";
/// `omp auth export`'s file name in the job directory.
pub const SIGN_INS: &str = "sign-ins.json";
/// Where apply leaves [`manifest::Landed`], under the machine user's home.
pub const SENT: &str = ".config/aiden/sent.json";
/// The GitHub token's file name.
pub const TOKEN: &str = "github-token";
/// The bundle's working-tree commit ref.
pub const REF: &str = "refs/aiden/cloud";
/// Apply's exit status when a thin bundle needs full history.
pub const NEEDS_HISTORY: u8 = 3;
/// The machine image's Aiden executable.
pub const MACHINE_AIDEN: &str = "/opt/aiden/aiden";
/// The daemon window holding the hidden apply pane.
pub const WORK_WINDOW: &str = "aiden-cloud";

/// What login shell `shell` is typed to resume omp session `file`.
///
/// `shell` is the shell's program (empty: the user's; `None`: one Aiden
/// can't name, a remote host's default). The line is `omp --resume 'FILE'`
/// quoted for it, a shell Aiden can't name taken for a POSIX one where the
/// file is a POSIX path. In a named shell of no known flavor (cmd.exe,
/// xonsh, …), or one Aiden can't name on a Windows host, the file goes bare
/// when no shell reads anything in it as syntax, else `None`; `None` too
/// for a file that is no session file.
pub fn resume_line(shell: Option<&str>, file: &str) -> Option<String> {
	crate::daemon::typed_resume(shell, file)
}

/// The job-directory file name of checkout `index`'s bundle.
pub fn bundle_name(index: usize) -> String {
	format!("cloud-{index}.bundle")
}

/// The job-directory file name of conversation `index`'s archive.
pub fn archive_name(index: usize) -> String {
	format!("conversation-{index}.tar")
}

/// Dispatches `aiden cloud apply DIR` on the machine.
pub fn main() -> ExitCode {
	let args: Vec<String> = std::env::args().skip(2).collect();
	match args.as_slice() {
		[command, dir] if command == "apply" => apply::run(Path::new(dir)),
		[command, dir] if command == "pack" => pack::run(Path::new(dir)),
		_ => {
			aiden_trace::errln!("{}", aiden_i18n::tr!("daemon.cloud.usage_apply_pack_dir"));
			ExitCode::from(2)
		},
	}
}

/// A safe project name, at most 64 ASCII characters, derived from the root
/// folder.
pub fn project_name(root: &Path) -> String {
	let name: String = root
		.file_name()
		.map_or_default(|n| n.to_string_lossy().into_owned())
		.chars()
		.map(|c| {
			if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
				c
			} else {
				'-'
			}
		})
		.take(64)
		.collect();
	if name.is_empty() {
		String::from("project")
	} else {
		name
	}
}

/// Preserves a checkout's home-relative location, otherwise uses its project
/// name.
pub fn destination(root: &Path, home: Option<&Path>) -> String {
	if let Some(relative) = home.and_then(|home| root.strip_prefix(home).ok())
		&& !relative.is_empty()
	{
		return PathBuf::from("~")
			.join(relative)
			.to_string_lossy()
			.into_owned();
	}
	format!("~/{}", project_name(root))
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn project_names_are_safe_folder_names() {
		assert_eq!(project_name(Path::new("/w/my repo")), "my-repo");
		assert_eq!(project_name(Path::new("/w/aiden.rbc.com_v2")), "aiden.rbc.com_v2");
		assert_eq!(project_name(Path::new("/w/ünïcode")), "-n-code");
		assert_eq!(project_name(Path::new("/")), "project");
		assert_eq!(project_name(&Path::new("/w").join("x".repeat(80))).len(), 64);
	}
	/// A named shell of no known flavor (cmd.exe, where `'` quotes nothing
	/// and `&` runs a command), or one Aiden can't name on a Windows host, is
	/// typed a file only bare, when it holds nothing any shell reads as
	/// syntax; the known flavors, and a shell Aiden can't name on a host of
	/// POSIX paths, quote a file holding `'`, spaces and `&` as one
	/// argument, on disk or not.
	#[test]
	fn a_resume_is_typed_only_in_a_shell_aiden_quotes_for() {
		// An absolute path on every system.
		let root = if cfg!(windows) { "C:/" } else { "/" };
		let named = [
			Some("cmd.exe"),
			Some(r"C:\Windows\System32\cmd.exe"),
			Some("/usr/bin/xonsh"),
			Some("elvish"),
		];
		// A shell Aiden can't name, on a host whose paths are Windows'.
		let unknown: &[Option<&str>] = if cfg!(windows) { &[None] } else { &[] };
		let unknown = named.iter().chain(unknown).copied();
		let plain = format!("{root}home/me/.omp/sessions/1_a-b.c.jsonl");
		for shell in unknown.clone() {
			let bare = format!("omp --resume {plain}");
			assert_eq!(resume_line(shell, &plain), Some(bare), "{shell:?}");
		}
		// A drive path is absolute (a session file) on Windows only.
		if cfg!(windows) {
			let drive = r"C:\Users\me\.omp\sessions\1_a-b.jsonl";
			assert_eq!(resume_line(None, drive), Some(format!("omp --resume {drive}")));
		}
		let special = " '\"&|;<>()$%!^~*?#{}[]`=,@+é\t";
		for c in special.chars() {
			let file = format!("{root}s/a{c}b.jsonl");
			for shell in unknown.clone() {
				assert_eq!(resume_line(shell, &file), None, "{shell:?}: {file}");
			}
		}
		let file = format!("{root}s/it's a b&calc&.jsonl");
		let posix = format!(r"omp --resume '{root}s/it'\''s a b&calc&.jsonl'");
		for (shell, line) in [
			("/bin/zsh", posix.clone()),
			("-bash", posix),
			("fish", format!(r"omp --resume '{root}s/it\'s a b&calc&.jsonl'")),
			("pwsh.exe", format!("omp --resume '{root}s/it''s a b&calc&.jsonl'")),
			("nu", format!(r#"omp --resume "{root}s/it's a b&calc&.jsonl""#)),
		] {
			assert_eq!(resume_line(Some(shell), &file), Some(line), "{shell}");
		}
		// A remote host's default shell: POSIX quotes for a POSIX path, never
		// for a drive path, even one in a `file:` URL's form.
		let posix = r"omp --resume '/s/it'\''s a b&calc&.jsonl'";
		if cfg!(unix) {
			assert_eq!(resume_line(None, "/s/it's a b&calc&.jsonl").as_deref(), Some(posix));
			assert_eq!(resume_line(None, "/C:/s/a b&calc&.jsonl"), None);
		}
		assert_eq!(resume_line(Some("/bin/zsh"), "relative.jsonl"), None, "no session file");
		assert_eq!(resume_line(None, "relative.jsonl"), None, "no session file");
	}
	#[test]
	fn destination_preserves_home_relative_location() {
		let home = Some(Path::new("/Users/can"));
		assert_eq!(destination(Path::new("/Users/can/work/pi"), home), "~/work/pi");
		assert_eq!(destination(Path::new("/opt/pi"), home), "~/pi");
		assert_eq!(destination(Path::new("/Users/candy/pi"), home), "~/pi");
		assert_eq!(destination(Path::new("/opt/pi"), None), "~/pi");
	}
}
