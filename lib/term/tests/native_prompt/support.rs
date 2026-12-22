//! What every shell's native prompt test needs: a throwaway home for the
//! shell's startup files, finding the shell, and the screen read back. Each
//! shell's tests spawn it themselves, with the pane's own environment
//! (`AIDEN_PROMPT_ENV`, `AIDEN_PROMPT_FILE`) as the daemon passes it.

use std::{
	path::{Path, PathBuf},
	process::Command,
	thread,
	time::{Duration, Instant},
};

use aiden_term::{PromptConfig, PromptStyle, RowBar, Terminal};

/// How long a shell gets to draw a prompt or run a line.
pub const PATIENCE: Duration = Duration::from_secs(20);

/// A home directory of its own, removed when dropped. `XDG_CONFIG_HOME`,
/// `XDG_DATA_HOME` and `XDG_CACHE_HOME` point below it, so fish, nushell and
/// PowerShell read their startup files from it too. On macOS it also serves
/// as `TMPDIR`.
pub struct Home {
	/// The directory.
	pub dir: PathBuf,
}

impl Home {
	/// An empty home named after `tag`.
	pub fn new(tag: &str) -> Self {
		let dir = std::env::temp_dir().join(format!("aiden-npp-{tag}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(&dir).expect("create home");
		// The path the shell reports (macOS's temp directory is a symlink).
		Self { dir: std::fs::canonicalize(&dir).unwrap_or(dir) }
	}

	/// Writes `contents` to `relative` (directories created as needed).
	pub fn write(&self, relative: &str, contents: &str) {
		let path = self.dir.join(relative);
		if let Some(parent) = path.parent() {
			std::fs::create_dir_all(parent).expect("create directory");
		}
		std::fs::write(path, contents).expect("write file");
	}

	/// The environment a shell starts from: `PATH` and the locale from this
	/// process, everything else pointing into this home.
	pub fn env(&self) -> Vec<(String, String)> {
		let home = self.dir.to_string_lossy().into_owned();
		vec![
			("PATH".to_owned(), std::env::var("PATH").unwrap_or_default()),
			("HOME".to_owned(), home.clone()),
			// On macOS, .NET needs TMPDIR to open PSReadLine's history mutex.
			#[cfg(target_os = "macos")]
			("TMPDIR".to_owned(), home.clone()),
			("LANG".to_owned(), "en_US.UTF-8".to_owned()),
			("XDG_CONFIG_HOME".to_owned(), format!("{home}/.config")),
			("XDG_DATA_HOME".to_owned(), format!("{home}/.local/share")),
			("XDG_CACHE_HOME".to_owned(), format!("{home}/.cache")),
		]
	}
}

impl Drop for Home {
	fn drop(&mut self) {
		let _ = std::fs::remove_dir_all(&self.dir);
	}
}

/// The blank columns a preset's prompt takes, as it comes; `None` for
/// `imported`, whose prompt the shell draws.
pub fn columns(style: PromptStyle) -> Option<u16> {
	(style != PromptStyle::Imported)
		.then(|| PromptConfig { style, ..PromptConfig::default() }.prompt_columns())
}

/// The path of `name` on `PATH`; `None` (the test skips) when it isn't there.
pub fn which(name: &str) -> Option<PathBuf> {
	aiden_os::path::which(name, &std::env::var_os("PATH")?, None)
}

/// Pumps `term` until `check` holds or `timeout` passes.
pub fn wait_until(
	term: &mut Terminal,
	timeout: Duration,
	mut check: impl FnMut(&Terminal) -> bool,
) -> bool {
	let deadline = Instant::now() + timeout;
	loop {
		term.pump();
		if check(term) {
			return true;
		}
		if Instant::now() >= deadline {
			return false;
		}
		thread::sleep(Duration::from_millis(20));
	}
}

/// The visible grid, rows joined by newlines.
pub fn screen_text(term: &Terminal) -> String {
	(0..term.screen().rows())
		.map(|row| {
			term
				.screen()
				.runs(row)
				.into_iter()
				.map(|run| run.text)
				.collect::<String>()
		})
		.collect::<Vec<_>>()
		.join("\n")
}

/// The bars on the screen, top to bottom, with the rows they stand above.
pub fn bars(term: &Terminal) -> Vec<(u16, RowBar)> {
	(0..term.screen().rows())
		.filter_map(|row| Some((row, term.screen().prompt_bar(row)?)))
		.collect()
}

/// The live bar's row, if a prompt with a bar is up.
pub fn live_bar(term: &Terminal) -> Option<(u16, RowBar)> {
	bars(term).into_iter().find(|(_, bar)| bar.live())
}

/// Whether `PSReadLine` reads the line of the last prompt in `raw`: it starts
/// by asking where the cursor is, which [`Terminal::pump`] answers, and drops
/// what was typed before the answer.
pub fn reading(raw: &[u8]) -> bool {
	let last = |needle: &[u8]| {
		raw.windows(needle.len())
			.rposition(|window| window == needle)
	};
	last(b"\x1b[6n") > last(b"\x1b]133;B\x07")
}

/// Makes a named pipe at `path`: a command that reads it runs until the test
/// writes it, however long the test takes to look.
pub fn fifo(path: &Path) {
	let made = Command::new("mkfifo")
		.arg(path)
		.status()
		.expect("runs mkfifo");
	assert!(made.success(), "mkfifo {}", path.display());
}

/// Types `line` and Enter.
pub fn run(term: &mut Terminal, line: &str) {
	term.write(line.as_bytes());
	term.write(b"\r");
}

/// What the screen showed, for a failed assertion.
pub fn dump(term: &Terminal) -> String {
	let rows: Vec<_> = bars(term)
		.iter()
		.map(|(row, bar)| (*row, bar.state))
		.collect();
	format!("bars (row, state) {rows:?}:\n{}", screen_text(term))
}
