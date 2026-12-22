//! nushell: a `config.nu` that sets prompts of its own doesn't keep nu from
//! drawing the preset's native prompt from its first prompt on. nu reports
//! only the shell's state and prints blank columns; Aiden draws the bar and
//! the prompt character, and the bar follows the prompt.

use std::{
	path::{Path, PathBuf},
	thread,
	time::{Duration, Instant},
};

use serde_json::Value;
use aiden_term::{
	Config, PromptConfig, PromptStyle, ShellIntegration, SpawnOptions, Tee, Terminal,
	prompt_bar::{BarState, StyledRun},
};

use crate::support::{
	Home, PATIENCE, bars, columns, dump, fifo, live_bar, run, screen_text, which,
};

/// Where nu reads its configuration from below a [`Home`]
/// (`XDG_CONFIG_HOME/nushell`).
const CONFIG_PATH: &str = ".config/nushell/config.nu";

/// nu's environment file, which it would create (and say so) when missing.
const ENV_PATH: &str = ".config/nushell/env.nu";

/// A configuration with prompts of its own (as starship or a theme sets
/// them), which also leaves a mark that it ran and activates a virtual
/// environment. No hints: nu draws them after the cursor.
const CONFIG: &str = "\
$env.config.show_banner = false
$env.config.show_hints = false
$env.CONFIG_RAN = 'yes'
$env.VIRTUAL_ENV = '/opt/venvs/a \"b\"'
$env.PROMPT_COMMAND = {|| 'CONFIG' }
$env.PROMPT_COMMAND_RIGHT = {|| 'RIGHT-SIDE' }
$env.PROMPT_INDICATOR = '> '
$env.TRANSIENT_PROMPT_COMMAND = 'TRANSIENT> '
";

/// A configuration whose prompts show the status they see.
const STATUS_CONFIG: &str = "\
$env.config.show_banner = false
$env.config.show_hints = false
$env.PROMPT_COMMAND = {|| $'OWN[($env.LAST_EXIT_CODE)]' }
$env.PROMPT_COMMAND_RIGHT = {|| $'OWN-RIGHT[($env.LAST_EXIT_CODE)]' }
$env.PROMPT_INDICATOR = '> '
";

/// The variables the shell reports, as Aiden names them at spawn.
const PROMPT_ENV: &str = "HOME:PATH:VIRTUAL_ENV:AWS_PROFILE";

/// `nu` on a pseudoterminal, with everything it wrote.
struct Session {
	term:    Terminal,
	/// The output so far.
	raw:     Vec<u8>,
	/// The blank columns the style's prompt takes.
	columns: u16,
	/// The pane's control file (`AIDEN_PROMPT_FILE`), which says the style.
	file:    PathBuf,
}

impl Session {
	/// `nu -l` in `cwd`, reading `config` from `home`, with the native
	/// prompt in `style`; `None` (the test skips) when it isn't installed.
	fn start(home: &Home, config: &str, cwd: &Path, style: PromptStyle) -> Option<Self> {
		let nu = which("nu")?;
		home.write(CONFIG_PATH, config);
		home.write(ENV_PATH, "");
		let file = home.dir.join("prompt-control");
		write_control(&file, style);
		// The pane's own variables, as the session passes them: never taken
		// from the environment the shell starts from.
		let pane = [
			("AIDEN_PROMPT_ENV".to_owned(), PROMPT_ENV.to_owned()),
			("AIDEN_PROMPT_FILE".to_owned(), file.to_string_lossy().into_owned()),
		];
		let program = nu.to_string_lossy();
		let term = Terminal::spawn_with(
			SpawnOptions {
				program: &program,
				args: &["-l"],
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
		.expect("spawn nu");
		Some(Self { term, raw: Vec::new(), columns: columns(style).unwrap_or(0), file })
	}

	/// Switches the pane to `style` as Aiden does when a style is picked or
	/// previewed: the screen draws it now, the shell from its next prompt.
	fn switch(&mut self, style: PromptStyle) {
		write_control(&self.file, style);
		let config = PromptConfig { style, ..self.term.screen().prompt_config().clone() };
		self.term.screen_mut().set_prompt_config(config);
		self.columns = columns(style).unwrap_or(0);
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

	/// Waits for the prompt of the `count`th state the shell sends, with the
	/// cursor after its blank columns, and returns the prompt's row.
	fn prompt(&mut self, count: usize) -> u16 {
		let columns = self.columns;
		let up = self.wait_raw(|term, raw| {
			states_sent(raw) >= count && prompt_drawn(raw) && prompt_row(term, columns).is_some()
		});
		assert!(up, "no prompt with state #{count}:\n{}", dump(&self.term));
		prompt_row(&self.term, columns).expect("a prompt")
	}

	/// Runs `line` at the prompt and returns the row of the next prompt.
	fn run(&mut self, line: &str) -> u16 {
		let count = states_sent(&self.raw) + 1;
		run(&mut self.term, line);
		self.prompt(count)
	}

	/// The shell state of the last prompt (`npp;s`).
	fn state(&self) -> Value {
		let at = self
			.raw
			.windows(STATE.len())
			.rposition(|window| window == STATE)
			.expect("a shell state");
		let body = &self.raw[at + STATE.len()..];
		let end = body
			.array_windows()
			.position(|window| window == b"\x1b\\")
			.expect("the state's end");
		serde_json::from_slice(&body[..end]).expect("the state is JSON")
	}

	/// The prompt character Aiden draws over the live prompt's columns.
	fn prompt_char(&self) -> StyledRun {
		let (_, bar) = live_bar(&self.term).expect("a live bar");
		bar.bar
			.prefix
			.0
			.iter()
			.find(|run| !run.text.trim().is_empty())
			.cloned()
			.unwrap_or_else(|| panic!("no prompt character in {:?}", bar.bar.prefix))
	}
}

/// Writes `style`'s control file line, replacing the file at once as Aiden
/// does.
fn write_control(file: &Path, style: PromptStyle) {
	let columns = columns(style).unwrap_or(0);
	let temporary = file.with_extension("new");
	std::fs::write(&temporary, format!("{}\t{columns}\n", style.name()))
		.expect("write the control file");
	std::fs::rename(&temporary, file).expect("replace the control file");
}

/// What starts a shell state message.
const STATE: &[u8] = b"\x1b_npp;s;";

/// How many shell states `raw` sends.
fn states_sent(raw: &[u8]) -> usize {
	count(raw, STATE)
}

/// How often `needle` is in `raw`.
fn count(raw: &[u8], needle: &[u8]) -> usize {
	raw.windows(needle.len())
		.filter(|window| window == &needle)
		.count()
}

/// Whether the prompt of the last state sent is out: its end is marked.
fn prompt_drawn(raw: &[u8]) -> bool {
	raw.windows(STATE.len())
		.rposition(|window| window == STATE)
		.is_some_and(|at| count(&raw[at..], b"\x1b]133;B") > 0)
}

/// The row of the prompt the cursor is on, right after its `columns`, when
/// the live bar stands above it.
fn prompt_row(term: &Terminal, columns: u16) -> Option<u16> {
	let (row, _) = live_bar(term)?;
	(term.screen().cursor_cell()? == (row, columns)).then_some(row)
}

/// The text of `row`, without trailing blanks.
fn row_text(term: &Terminal, row: u16) -> String {
	term
		.screen()
		.runs(row)
		.into_iter()
		.map(|run| run.text)
		.collect()
}

/// Every bar on the screen: its row and state.
fn bar_states(term: &Terminal) -> Vec<(u16, BarState)> {
	bars(term)
		.into_iter()
		.map(|(row, bar)| (row, bar.state))
		.collect()
}

#[test]
fn nu_draws_the_first_prompt_natively_whatever_prompt_config_nu_sets() {
	let home = Home::new("nu-first");
	let Some(mut session) = Session::start(&home, CONFIG, &home.dir, PromptStyle::Lean) else {
		return;
	};
	let row = session.prompt(1);
	let text = screen_text(&session.term);
	assert!(!text.contains("CONFIG") && !text.contains("RIGHT-SIDE"), "{}", dump(&session.term));
	// The prompt in the grid is blank columns; Aiden draws lean's `❯` over
	// them.
	assert_eq!(row_text(&session.term, row).trim(), "", "{}", dump(&session.term));
	assert_eq!(session.prompt_char().text, "❯");
	// nu reports only what the shell knows: nothing ran yet; the reported
	// variables that are set, as config.nu left them.
	let state = session.state();
	assert_eq!(state["status"], 0, "{state}");
	assert!(state.get("duration_ms").is_none(), "nothing ran yet: {state}");
	assert!(state["uid"].as_u64().is_some_and(|uid| uid > 0), "{state}");
	assert!(state["jobs"].is_u64(), "{state}");
	let env = &state["env"];
	assert_eq!(env["HOME"], home.dir.to_string_lossy().as_ref(), "{state}");
	assert_eq!(env["VIRTUAL_ENV"], "/opt/venvs/a \"b\"", "{state}");
	// PATH, a list in nu, as the programs it starts get it.
	assert!(env["PATH"].as_str().is_some_and(|path| path.contains('/')), "{state}");
	assert!(env.get("AWS_PROFILE").is_none(), "not set: {state}");
	// config.nu did run, and what the shell starts doesn't see the variables
	// Aiden passed it.
	session.run(
		r#"print $"CONFIG-($env.CONFIG_RAN)-(^sh -c 'echo "child:[${AIDEN_PROMPT_COLUMNS-none}${AIDEN_PROMPT_ENV-none}]"')""#,
	);
	let text = screen_text(&session.term);
	assert!(text.contains("CONFIG-yes-child:[nonenone]"), "{text}");
	// Neither the prompt nor its transient twin drew the user's.
	assert!(!text.contains("CONFIG>") && !text.contains("RIGHT-SIDE"), "{text}");
	assert!(!text.contains("TRANSIENT"), "{text}");
	assert!(session.state()["duration_ms"].is_u64(), "{}", session.state());
	// A prompt set at the prompt is taken over again by the next one.
	session.run("$env.PROMPT_COMMAND = {|| 'LATER' }");
	session.run("print again");
	assert!(!screen_text(&session.term).contains("LATER>"), "{}", dump(&session.term));
}

#[test]
fn nu_reports_how_the_last_command_line_ended() {
	let home = Home::new("nu-status");
	let Some(mut session) = Session::start(&home, CONFIG, &home.dir, PromptStyle::Lean) else {
		return;
	};
	session.prompt(1);
	let ok = session.prompt_char();
	// A program's exit status, in the color of the prompt character Aiden
	// draws.
	session.run("^sh -c 'exit 3'");
	assert_eq!(session.state()["status"], 3, "{}", session.state());
	assert!(session.state()["duration_ms"].is_u64(), "{}", session.state());
	assert_ne!(session.prompt_char(), ok, "{}", dump(&session.term));
	// An empty line runs nothing: the status stays, without a duration.
	session.run("");
	assert_eq!(session.state()["status"], 3, "{}", session.state());
	assert!(session.state().get("duration_ms").is_none(), "{}", session.state());
	// How long a command line took, in milliseconds.
	let row = session.run("sleep 200ms");
	assert!(
		session.state()["duration_ms"]
			.as_u64()
			.is_some_and(|ms| ms >= 200),
		"{}",
		session.state()
	);
	assert_eq!(session.state()["status"], 0, "{}", session.state());
	assert_eq!(session.prompt_char(), ok, "{}", dump(&session.term));
	// Ctrl+C abandons the line: a new prompt, without the last command's
	// duration.
	session.term.write(b"abc");
	assert!(session.wait(|term| row_text(term, row).ends_with("abc")), "{}", dump(&session.term));
	let count = states_sent(&session.raw) + 1;
	session.term.write(b"\x03");
	session.prompt(count);
	assert!(session.state().get("duration_ms").is_none(), "{}", session.state());
}

#[test]
fn nu_keeps_one_current_bar_that_follows_the_prompt() {
	let home = Home::new("nu-bars");
	let Some(mut session) = Session::start(&home, CONFIG, &home.dir, PromptStyle::Lean) else {
		return;
	};
	let mut rows = vec![session.prompt(1)];
	for line in ["print one", "print two", "print three"] {
		rows.push(session.run(line));
	}
	// Each prompt: the command's output, then the next prompt's row.
	for &[a, b] in rows.array_windows() {
		assert_eq!(b, a + 2, "{}", dump(&session.term));
	}
	assert_eq!(states_sent(&session.raw), rows.len(), "one state per prompt");
	let expected = [BarState::Collapsed, BarState::Collapsed, BarState::Collapsed, BarState::Live];
	let expected: Vec<_> = rows.iter().copied().zip(expected).collect();
	assert_eq!(bar_states(&session.term), expected, "{}", dump(&session.term));

	// While a command runs, its prompt's bar stays current; the next prompt
	// takes over from it.
	let row = rows[3];
	// The `read` runs until the test opens the gate.
	let gate = home.dir.join("gate");
	fifo(&gate);
	run(&mut session.term, "^sh -c 'read v <gate'");
	let running = session.wait(|term| {
		!term.screen().prompt_bar_up() && term.screen().cursor_cell() == Some((row + 1, 0))
	});
	assert!(running, "{}", dump(&session.term));
	assert_eq!(live_bar(&session.term).map(|(at, _)| at), Some(row), "{}", dump(&session.term));
	std::fs::write(&gate, "\n").expect("opens the gate");
	let next = session.prompt(5);
	assert_eq!(next, row + 1, "{}", dump(&session.term));
	let states = bar_states(&session.term);
	assert_eq!(
		states[states.len() - 2..],
		[(row, BarState::Collapsed), (next, BarState::Live)],
		"{}",
		dump(&session.term)
	);

	// A redraw sends no new state: the current bar follows the prompt to the
	// top of the cleared screen.
	session.term.write(b"\x0c");
	let columns = session.columns;
	let moved = session.wait(|term| prompt_row(term, columns) == Some(0));
	assert!(moved, "{}", dump(&session.term));
	assert_eq!(states_sent(&session.raw), 5, "{}", dump(&session.term));
	assert_eq!(bar_states(&session.term), [(0, BarState::Live)], "{}", dump(&session.term));
}

#[test]
fn nu_edits_right_after_the_blank_columns() {
	let home = Home::new("nu-cursor");
	let Some(mut session) = Session::start(&home, CONFIG, &home.dir, PromptStyle::Lean) else {
		return;
	};
	let row = session.prompt(1);
	let columns = usize::from(session.columns);
	assert!(columns > 0, "lean has a prompt character");
	session.term.write(b"print typed");
	let expected = format!("{}print typed", " ".repeat(columns));
	let typed = session.wait(|term| {
		row_text(term, row) == expected
			&& term.screen().cursor_cell() == Some((row, expected.chars().count() as u16))
	});
	assert!(typed, "{}", dump(&session.term));
}

#[test]
fn nu_keeps_its_own_prompt_with_imported_and_switches_at_the_next_prompt() {
	// The user's own powerlevel10k configuration is zsh's: nu draws its own
	// prompt, marked, and still reports its state for previews.
	let home = Home::new("nu-imported");
	let Some(mut session) = Session::start(&home, STATUS_CONFIG, &home.dir, PromptStyle::Imported)
	else {
		return;
	};
	let shown =
		session.wait_raw(|term, raw| screen_text(term).contains("OWN[0]> ") && states_sent(raw) == 1);
	assert!(shown, "{}", dump(&session.term));
	run(&mut session.term, "^false");
	let own = session.wait_raw(|term, raw| {
		let text = screen_text(term);
		text.contains("OWN[1]> ")
			&& text.contains("OWN-RIGHT[1]")
			&& states_sent(raw) == 2
			// Input goes right after it, on its row.
			&& term.screen().cursor_cell().is_some_and(|(row, col)| {
				col == 8 && row_text(term, row).starts_with("OWN[1]> ")
			})
	});
	assert!(own, "{}", dump(&session.term));
	assert_eq!(session.state()["status"], 1, "{}", session.state());
	assert!(bars(&session.term).is_empty(), "{}", dump(&session.term));
	// To a preset: its columns, the user's prompt gone.
	session.switch(PromptStyle::Classic);
	let row = session.run("print done");
	assert_eq!(row_text(&session.term, row).trim(), "", "{}", dump(&session.term));
	assert_eq!(session.term.screen().cursor_cell(), Some((row, session.columns)));
	assert_eq!(session.state()["status"], 0, "{}", session.state());
	// Back to the user's own, from the next prompt on.
	session.switch(PromptStyle::Imported);
	run(&mut session.term, "^false");
	let back = session.wait_raw(|term, raw| {
		states_sent(raw) == 4
			&& term
				.screen()
				.cursor_cell()
				.is_some_and(|(row, col)| col == 8 && row_text(term, row).starts_with("OWN[1]> "))
	});
	assert!(back, "{}", dump(&session.term));
	assert!(live_bar(&session.term).is_none(), "{}", dump(&session.term));
}
