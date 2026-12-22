//! PowerShell: `pwsh`, whose profile sets a prompt of its own, has the
//! preset's prompt drawn by the terminal from its first prompt on: the shell
//! reports its state before each prompt and prints blank columns, the
//! terminal draws the bar above them and the prompt character over them, and
//! `PSReadLine` edits the line after them.

use std::{
	path::Path,
	thread,
	time::{Duration, Instant},
};

use serde_json::Value;
use aiden_term::{
	Config, PromptConfig, PromptStyle, ShellIntegration, SpawnOptions, Tee, Terminal,
	prompt_bar::{BarLook, BarState, StyledRun},
};

use crate::support::{
	Home, PATIENCE, bars, columns, dump, fifo, live_bar, reading, run, screen_text, which,
};

/// Where pwsh reads the profile from below a [`Home`].
const PROFILE_PATH: &str = ".config/powershell/Microsoft.PowerShell_profile.ps1";

/// A profile with a prompt of its own, which also leaves a mark that it ran.
const PROFILE: &str = "\
$global:profileRan = 'yes'
function prompt { 'PROFILE> ' }
";

/// The environment variables the shell is asked to report.
const REPORTED: &str = "PATH:HOME:NPP_MARKER";

/// The start of a state message.
const STATE: &[u8] = b"\x1b_npp;s;";

/// The mark that starts a prompt, or a redraw of it.
const PROMPT_START: &[u8] = b"\x1b]133;A;redraw=0\x07";

/// `pwsh` on a pseudoterminal, with everything it wrote.
struct Session {
	term:  Terminal,
	/// The output so far.
	raw:   Vec<u8>,
	/// The native prompt's style.
	style: PromptStyle,
}

impl Session {
	/// `pwsh` in `cwd`, reading its profile from `home`, with the native
	/// prompt in `style`, asked to report [`REPORTED`]; `None` (the test
	/// skips) when it isn't installed.
	fn start(home: &Home, cwd: &Path, style: PromptStyle) -> Option<Self> {
		Self::start_with(home, cwd, style, None)
	}

	/// [`Self::start`], with `control` as the control file
	/// (`AIDEN_PROMPT_FILE`) when given.
	fn start_with(
		home: &Home,
		cwd: &Path,
		style: PromptStyle,
		control: Option<&Path>,
	) -> Option<Self> {
		let pwsh = which("pwsh")?.to_string_lossy().into_owned();
		// The pane's own variables, which the daemon passes as support's
		// `spawn` can't: no inherited ones count.
		let mut pane = vec![("AIDEN_PROMPT_ENV".to_owned(), REPORTED.to_owned())];
		if let Some(control) = control {
			pane.push(("AIDEN_PROMPT_FILE".to_owned(), control.to_string_lossy().into_owned()));
		}
		let term = Terminal::spawn_with(
			SpawnOptions {
				program: &pwsh,
				args: &["-NoLogo"],
				launcher: &[],
				cwd,
				cols: 100,
				rows: 24,
				config: Config::default(),
				shell_integration: ShellIntegration::NativePrompt(style),
				base_env: Some(&home.env()),
				env: &pane,
				resume: false,
			},
			aiden_thread::Wake::Noop,
		)
		.expect("spawn pwsh");
		Some(Self { term, raw: Vec::new(), style })
	}

	/// Pumps until `check` holds; false once [`PATIENCE`] has passed.
	fn wait(&mut self, mut check: impl FnMut(&Terminal) -> bool) -> bool {
		self.wait_raw(|term, _| check(term))
	}

	/// [`Self::wait`], with the output so far.
	fn wait_raw(&mut self, mut check: impl FnMut(&Terminal, &[u8]) -> bool) -> bool {
		let deadline = Instant::now() + PATIENCE;
		loop {
			let mut tee = Tee { raw: Some(std::mem::take(&mut self.raw)), ..Tee::default() };
			self.term.pump_tee(&mut tee);
			self.raw = tee.raw.unwrap_or_default();
			if check(&self.term, &self.raw) {
				return true;
			}
			if Instant::now() >= deadline {
				return false;
			}
			thread::sleep(Duration::from_millis(20));
		}
	}

	/// Waits for the `count`th state the shell sends, with the cursor on its
	/// prompt and `PSReadLine` reading, and returns the prompt's row.
	fn prompt(&mut self, count: usize) -> u16 {
		let up = self.wait_raw(|term, raw| {
			count_of(raw, STATE) >= count && prompt_row(term).is_some() && reading(raw)
		});
		assert!(up, "no prompt with state #{count}:\n{}", dump(&self.term));
		prompt_row(&self.term).expect("a prompt")
	}

	/// Runs `line` at the prompt and returns the row of the next prompt.
	fn run(&mut self, line: &str) -> u16 {
		let count = self.states().len() + 1;
		run(&mut self.term, line);
		self.prompt(count)
	}

	/// Every state the shell sent, oldest first.
	fn states(&self) -> Vec<Value> {
		let mut states = Vec::new();
		let mut rest = self.raw.as_slice();
		while let Some(start) = find(rest, STATE) {
			rest = &rest[start + STATE.len()..];
			let end = find(rest, b"\x1b\\").expect("a terminated state");
			states.push(serde_json::from_slice(&rest[..end]).expect("the state is JSON"));
			rest = &rest[end..];
		}
		states
	}

	/// The state of the prompt that is up.
	fn state(&self) -> Value {
		self.states().pop().expect("a state")
	}

	/// The columns the style's prompt takes.
	fn columns(&self) -> u16 {
		columns(self.style).expect("a preset")
	}
}

/// Where `needle` starts in `haystack`.
fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
	haystack
		.windows(needle.len())
		.position(|window| window == needle)
}

/// How many times `needle` is in `raw`.
fn count_of(raw: &[u8], needle: &[u8]) -> usize {
	raw.windows(needle.len())
		.filter(|window| *window == needle)
		.count()
}

/// The row of the prompt the cursor is on, when the live bar stands above it
/// and the prompt is out.
fn prompt_row(term: &Terminal) -> Option<u16> {
	let (row, _) = live_bar(term)?;
	let (cursor_row, cursor_col) = term.screen().cursor_cell()?;
	(cursor_row == row && cursor_col > 0).then_some(row)
}

/// The text of `row`, without its trailing unwritten blanks.
fn row_text(term: &Terminal, row: u16) -> String {
	term
		.screen()
		.runs(row)
		.into_iter()
		.map(|run| run.text)
		.collect()
}

/// The prompt character the terminal draws for the live bar's prompt.
fn prompt_char(term: &Terminal) -> StyledRun {
	let (_, bar) = live_bar(term).expect("a live bar");
	bar.bar
		.prefix
		.0
		.iter()
		.find(|run| !run.text.trim().is_empty())
		.cloned()
		.unwrap_or_else(|| panic!("no prompt character: {bar:?}"))
}

/// The plain text of the live bar's left side.
fn bar_left(term: &Terminal) -> Option<String> {
	let (_, bar) = live_bar(term)?;
	Some(match &bar.bar.look {
		BarLook::Styled(styled) => styled.left.iter().map(|entry| entry.plain()).collect(),
		BarLook::Shaped(shaped) => shaped.left.iter().map(|block| block.text.plain()).collect(),
		BarLook::Native { left, .. } => left
			.iter()
			.flat_map(|segment| &segment.spans)
			.map(|span| span.text.as_str())
			.collect(),
	})
}

/// The rows holding a bar in `state`.
fn rows_in(term: &Terminal, state: BarState) -> Vec<u16> {
	bars(term)
		.into_iter()
		.filter(|(_, bar)| bar.state == state)
		.map(|(row, _)| row)
		.collect()
}

/// This process's uid, which the shell it starts has too.
fn uid() -> u64 {
	let out = std::process::Command::new("id")
		.arg("-u")
		.output()
		.expect("run id");
	String::from_utf8_lossy(&out.stdout)
		.trim()
		.parse()
		.expect("a uid")
}

#[test]
fn the_first_prompt_is_native_whatever_prompt_the_profile_sets() {
	let home = Home::new("pwsh-first");
	home.write(PROFILE_PATH, PROFILE);
	let Some(mut session) = Session::start(&home, &home.dir, PromptStyle::Lean) else {
		return;
	};
	let row = session.prompt(1);
	assert!(!screen_text(&session.term).contains("PROFILE>"), "{}", dump(&session.term));
	// The terminal draws the prompt character over the blank columns.
	assert_eq!(row_text(&session.term, row).trim(), "", "{}", dump(&session.term));
	assert_eq!(prompt_char(&session.term).text.trim(), "❯");
	let state = session.state();
	assert_eq!(state["status"], 0, "{state}");
	assert!(state.get("duration_ms").is_none(), "nothing ran yet: {state}");
	assert_eq!(state["jobs"], 0, "{state}");
	assert_eq!(state["uid"], uid(), "{state}");
	// The variables asked for that are set, and no others.
	let env = state["env"].as_object().expect("the environment");
	assert_eq!(env["HOME"], home.dir.to_string_lossy().as_ref(), "{state}");
	// pwsh puts its own directory first.
	let path = std::env::var("PATH").unwrap_or_default();
	assert!(
		env["PATH"]
			.as_str()
			.is_some_and(|value| value.ends_with(&path)),
		"{state}"
	);
	assert_eq!(env.len(), 2, "{state}");
	// The profile did run; the variables are read at every prompt; what the
	// shell starts doesn't see AIDEN_PROMPT_*.
	session.run(
		r#"$env:NPP_MARKER = "a`"b\`tc"; Write-Output "PROFILE-$profileRan COLUMNS-$([bool] $env:AIDEN_PROMPT_COLUMNS) ENV-$([bool] $env:AIDEN_PROMPT_ENV)""#,
	);
	let text = screen_text(&session.term);
	assert!(text.contains("PROFILE-yes COLUMNS-False ENV-False"), "{text}");
	assert!(!text.contains("PROFILE>"), "{text}");
	let state = session.state();
	assert_eq!(state["env"]["NPP_MARKER"], "a\"b\\\tc", "{state}");
	assert!(state["duration_ms"].is_u64(), "{state}");
	// The terminal drew the bar from it.
	let (_, bar) = live_bar(&session.term).expect("a live bar");
	let drawn = bar.bar.shell_state().expect("a bar Aiden drew");
	assert_eq!(drawn.env.get("NPP_MARKER").map(String::as_str), Some("a\"b\\\tc"));
	assert_eq!(drawn.duration_ms, state["duration_ms"].as_u64());
}

#[test]
fn a_prompt_the_profile_defines_once_idle_does_not_take_over() {
	// Profiles put off loading a prompt framework until PowerShell is idle,
	// when the integration has long taken over the prompt.
	let home = Home::new("pwsh-idle");
	// The action leaves a file once it has run, for the test to wait on.
	let ran = home.dir.join("idle-ran");
	let profile = format!(
		"{PROFILE}$null = Register-EngineEvent -SourceIdentifier PowerShell.OnIdle -MaxTriggerCount \
		 1 -Action {{ $global:idle = 'ran'; function global:prompt {{ 'IDLE> ' }}; Set-Content \
		 -LiteralPath '{}' -Value ran }}\n",
		ran.display()
	);
	home.write(PROFILE_PATH, &profile);
	let Some(mut session) = Session::start(&home, &home.dir, PromptStyle::Lean) else {
		return;
	};
	session.prompt(1);
	// PSReadLine raises OnIdle once nothing was typed for 300 ms (answered,
	// it asks where the cursor is first).
	assert!(session.wait(|_| ran.exists()), "OnIdle never ran:\n{}", dump(&session.term));
	session.run(r#"Write-Output "IDLE-$idle""#);
	session.run("Write-Output again");
	let text = screen_text(&session.term);
	assert!(text.contains("IDLE-ran"), "{text}");
	assert!(!text.contains("IDLE>") && !text.contains("PROFILE>"), "{text}");
	// The subscription is a job that runs from its event on, but no
	// background job.
	assert_eq!(session.state()["jobs"], 0, "{}", session.state());
}

#[test]
fn the_state_counts_the_jobs_that_run() {
	let home = Home::new("pwsh-jobs");
	home.write(PROFILE_PATH, PROFILE);
	let Some(mut session) = Session::start(&home, &home.dir, PromptStyle::Lean) else {
		return;
	};
	session.prompt(1);
	session.run(
		"$job = Start-Job { Start-Sleep 60 }; while ($job.State -ne 'Running') { Start-Sleep \
		 -Milliseconds 50 }",
	);
	assert_eq!(session.state()["jobs"], 1, "{}", session.state());
	session.run("Remove-Job $job -Force");
	assert_eq!(session.state()["jobs"], 0, "{}", session.state());
}

#[test]
fn the_bar_shows_the_directory() {
	let home = Home::new("pwsh-dir");
	home.write(PROFILE_PATH, PROFILE);
	let dir = home.dir.join("work").join("proj");
	std::fs::create_dir_all(&dir).expect("create the directory");
	let Some(mut session) = Session::start(&home, &dir, PromptStyle::Lean) else {
		return;
	};
	session.prompt(1);
	let drawn = session.wait(|term| bar_left(term).is_some_and(|left| left.contains("proj")));
	assert!(drawn, "{:?}", live_bar(&session.term));
	// A `cd` shows at the next prompt.
	session.run("Set-Location ..");
	let moved = session.wait(|term| {
		bar_left(term).is_some_and(|left| left.contains("work") && !left.contains("proj"))
	});
	assert!(moved, "{:?}", live_bar(&session.term));
}

#[test]
fn the_prompt_reflects_the_status_of_the_last_command_line() {
	let home = Home::new("pwsh-status");
	home.write(PROFILE_PATH, PROFILE);
	let Some(mut session) = Session::start(&home, &home.dir, PromptStyle::Lean) else {
		return;
	};
	session.prompt(1);
	let ok = prompt_char(&session.term);
	// A program's exit status.
	session.run("sh -c 'sleep 0.2; exit 3'");
	let state = session.state();
	assert_eq!(state["status"], 3, "{state}");
	assert!(state["duration_ms"].as_u64().is_some_and(|ms| ms >= 200), "{state}");
	let failed = prompt_char(&session.term);
	assert_eq!(failed.text, ok.text);
	assert_ne!(failed.fg, ok.fg, "the error color");
	// An empty line runs nothing: the status stays, without a duration.
	session.run("");
	assert_eq!(session.state()["status"], 3, "{}", session.state());
	assert!(session.state().get("duration_ms").is_none(), "{}", session.state());
	// A cmdlet that fails, then the same program again: $LASTEXITCODE
	// tells only the second.
	session.run("Get-Item /no/such/npp-path");
	assert_eq!(session.state()["status"], 1, "{}", session.state());
	session.run("sh -c 'exit 3'");
	assert_eq!(session.state()["status"], 3, "{}", session.state());
	session.run("Write-Output fine");
	assert_eq!(session.state()["status"], 0, "{}", session.state());
	assert_eq!(prompt_char(&session.term), ok);
}

#[test]
fn every_prompt_sends_one_state_and_prints_no_lines_of_its_own() {
	let home = Home::new("pwsh-bars");
	home.write(PROFILE_PATH, PROFILE);
	let Some(mut session) = Session::start(&home, &home.dir, PromptStyle::Lean) else {
		return;
	};
	let mut rows = vec![session.prompt(1)];
	assert_eq!(rows[0], 0, "{}", dump(&session.term));
	for line in ["Write-Output one", "Write-Output two", "Write-Output three"] {
		rows.push(session.run(line));
	}
	assert_eq!(session.states().len(), 4);
	assert_eq!(rows_in(&session.term, BarState::Live), [rows[3]], "{}", dump(&session.term));
	assert_eq!(rows_in(&session.term, BarState::Collapsed), rows[..3], "{}", dump(&session.term));
	// Each prompt: its command line, the output, the next prompt (the
	// terminal spaces the bars).
	for &[a, b] in rows.array_windows() {
		assert_eq!(b, a + 2, "{}", dump(&session.term));
	}
	// A cleared screen starts with the prompt.
	assert_eq!(session.run("clear"), 0, "{}", dump(&session.term));
}

#[test]
fn the_bar_stays_while_the_command_runs_and_collapses_at_the_next_prompt() {
	let home = Home::new("pwsh-running");
	home.write(PROFILE_PATH, PROFILE);
	let Some(mut session) = Session::start(&home, &home.dir, PromptStyle::Lean) else {
		return;
	};
	let first = session.prompt(1);
	assert!(session.term.screen().prompt_bar_up());
	// The read runs until the test opens the gate.
	let gate = home.dir.join("gate");
	fifo(&gate);
	run(&mut session.term, "$null = [IO.File]::ReadAllText('gate')");
	let started = session.wait_raw(|_, raw| count_of(raw, b"\x1b]133;C") == 1);
	assert!(started, "{}", dump(&session.term));
	// The command runs under its prompt's bar, in full.
	let (row, bar) = live_bar(&session.term).expect("the bar of the running command");
	assert_eq!(row, first, "{}", dump(&session.term));
	assert_eq!(bar.state, BarState::Live);
	assert!(!session.term.screen().prompt_bar_up());
	std::fs::write(&gate, "\n").expect("opens the gate");
	let next = session.prompt(2);
	assert!(next > first, "{}", dump(&session.term));
	assert_eq!(rows_in(&session.term, BarState::Live), [next], "{}", dump(&session.term));
	assert_eq!(rows_in(&session.term, BarState::Collapsed), [first], "{}", dump(&session.term));
}

#[test]
fn a_redrawn_prompt_keeps_its_bar() {
	// PSReadLine redraws the prompt when a key handler asks (oh-my-posh's
	// transient prompt does), and at the top of the screen for Ctrl+L: the
	// prompt string again, but no new state.
	let home = Home::new("pwsh-redraw");
	let profile = format!(
		"{PROFILE}Set-PSReadLineKeyHandler -Chord Ctrl+g -ScriptBlock {{ \
		 [Microsoft.PowerShell.PSConsoleReadLine]::InvokePrompt() }}\n"
	);
	home.write(PROFILE_PATH, &profile);
	let Some(mut session) = Session::start(&home, &home.dir, PromptStyle::Lean) else {
		return;
	};
	session.prompt(1);
	let row = session.run("Write-Output one");
	let sent = session.states().len();
	let starts = count_of(&session.raw, PROMPT_START);
	for (redraw, key, at) in [(1, b"\x07", row), (2, b"\x07", row), (3, b"\x0c", 0), (4, b"\x07", 0)]
	{
		session.term.write(key);
		let redrawn = session.wait_raw(|term, raw| {
			count_of(raw, PROMPT_START) == starts + redraw && prompt_row(term) == Some(at)
		});
		assert!(redrawn, "redraw {redraw}:\n{}", dump(&session.term));
		assert_eq!(session.states().len(), sent, "redraw {redraw}");
		assert_eq!(rows_in(&session.term, BarState::Live), [at], "{}", dump(&session.term));
		assert_eq!(session.term.screen().cursor_cell(), Some((at, session.columns())));
	}
	assert!(!screen_text(&session.term).contains("one"), "{}", dump(&session.term));
	assert_eq!(bars(&session.term).len(), 1, "{}", dump(&session.term));
}

#[test]
fn a_resized_prompt_is_not_owed_a_redraw() {
	// PSReadLine draws no prompt again when the window is resized, so the
	// prompt reflows with the rest: held out of the reflow for a redraw, it
	// would be owed one for good, and a host waiting for it would wait on.
	let home = Home::new("pwsh-resize");
	home.write(PROFILE_PATH, PROFILE);
	let Some(mut session) = Session::start(&home, &home.dir, PromptStyle::Lean) else {
		return;
	};
	session.prompt(1);
	session.term.resize(60, 20);
	let screen = session.term.screen();
	assert!(!screen.prompt_redraw_pending(), "{}", dump(&session.term));
	assert!(screen.shell_prompt_ready(), "{}", dump(&session.term));
}

#[test]
fn psreadline_edits_right_after_the_prompt_columns() {
	let home = Home::new("pwsh-cursor");
	home.write(PROFILE_PATH, PROFILE);
	let Some(mut session) = Session::start(&home, &home.dir, PromptStyle::Lean) else {
		return;
	};
	let row = session.prompt(1);
	let columns = session.columns();
	assert_eq!(session.term.screen().cursor_cell(), Some((row, columns)), "{}", dump(&session.term));
	session.term.write(b"Write-Output typed");
	let expected = format!("{}Write-Output typed", " ".repeat(columns.into()));
	let typed = session.wait(|term| row_text(term, row) == expected);
	assert!(typed, "{}", dump(&session.term));
}

#[test]
fn imported_leaves_the_profiles_prompt_alone_and_reports_the_state() {
	// The user's own powerlevel10k configuration is zsh's: no takeover, but
	// the state goes out, so the terminal can show a preset at once.
	let home = Home::new("pwsh-imported");
	home.write(PROFILE_PATH, PROFILE);
	let Some(mut session) = Session::start(&home, &home.dir, PromptStyle::Imported) else {
		return;
	};
	let shown = session.wait_raw(|term, raw| screen_text(term).contains("PROFILE>") && reading(raw));
	assert!(shown, "{}", dump(&session.term));
	run(&mut session.term, "sh -c 'exit 4'");
	let done = session.wait_raw(|term, raw| {
		screen_text(term).matches("PROFILE>").count() == 2 && count_of(raw, STATE) == 2
	});
	assert!(done, "{}", dump(&session.term));
	assert!(bars(&session.term).is_empty(), "{}", dump(&session.term));
	assert_eq!(session.state()["status"], 4, "{}", session.state());
}

/// Has the screen draw in `style`, as the terminal does when the user picks
/// it.
fn pick(term: &mut Terminal, style: PromptStyle) {
	let config = PromptConfig { style, ..term.screen().prompt_config().clone() };
	term.screen_mut().set_prompt_config(config);
}

/// Replaces the control file at `path` with `style` and `columns`, as the
/// terminal does (a new file renamed over the old one).
fn control(path: &Path, style: &str, columns: u16) {
	let next = path.with_extension("next");
	std::fs::write(&next, format!("{style}\t{columns}\n")).expect("write the control file");
	std::fs::rename(&next, path).expect("replace the control file");
}

#[test]
fn a_style_picked_while_the_shell_runs_applies_at_its_next_prompt() {
	let home = Home::new("pwsh-switch");
	// The profile's own PSReadLine options, which only its prompt needs.
	home.write(PROFILE_PATH, &format!("{PROFILE}Set-PSReadLineOption -ExtraPromptLineCount 1\n"));
	let file = home.dir.join("prompt-control");
	control(&file, "lean", 2);
	let Some(mut session) = Session::start_with(&home, &home.dir, PromptStyle::Lean, Some(&file))
	else {
		return;
	};
	// What the shell has at the prompt that is up.
	let report = r#"Write-Output "EXTRA-$((Get-PSReadLineOption).ExtraPromptLineCount) FILE-$([bool] $env:AIDEN_PROMPT_FILE)""#;
	session.prompt(1);
	session.run(report);
	assert!(screen_text(&session.term).contains("EXTRA-0 FILE-False"), "{}", dump(&session.term));
	// To the profile's prompt, with its options back (the terminal draws
	// `imported` from the bars only zsh sends: none here). The prompt that is
	// up stays; an empty line brings the next.
	control(&file, "imported", 0);
	pick(&mut session.term, PromptStyle::Imported);
	let count = session.states().len() + 1;
	run(&mut session.term, "");
	let plain = session.wait_raw(|term, raw| {
		count_of(raw, STATE) == count
			&& reading(raw)
			&& term
				.screen()
				.cursor_cell()
				.is_some_and(|(row, _)| row_text(term, row).trim_end() == "PROFILE>")
	});
	assert!(plain, "{}", dump(&session.term));
	assert!(live_bar(&session.term).is_none(), "{}", dump(&session.term));
	let count = session.states().len() + 1;
	run(&mut session.term, report);
	let reported = session.wait_raw(|term, raw| {
		count_of(raw, STATE) == count
			&& reading(raw)
			&& screen_text(term).contains("EXTRA-1 FILE-False")
	});
	assert!(reported, "{}", dump(&session.term));
	// To a preset that takes more columns.
	control(&file, "classic", 3);
	pick(&mut session.term, PromptStyle::Classic);
	let row = session.run("");
	assert_eq!(session.term.screen().cursor_cell(), Some((row, 3)), "{}", dump(&session.term));
	session.run(report);
	assert_eq!(screen_text(&session.term).matches("EXTRA-0").count(), 2, "{}", dump(&session.term));
	// Without the file, the style the shell started with.
	std::fs::remove_file(&file).expect("remove the control file");
	let row = session.run("");
	assert_eq!(session.term.screen().cursor_cell(), Some((row, 2)), "{}", dump(&session.term));
}
