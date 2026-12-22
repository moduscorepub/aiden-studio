//! The `companion` world commands: Companion's states without omp (headless windows
//! never start it), and her Aiden tools run for real.

use std::{fmt, path::PathBuf, str::FromStr, sync::Arc, time::Instant};

use serde_json::Value;
use aiden_color::Rgba8;
use aiden_harness::{CommandError, Settle};
use aiden_window::{
	ClipboardData,
	grammar::{self, Arg, Grammar, Token},
};
use aiden_companion::{
	Answer, Call, Event, Origin, ToolState, Voice,
	schedule::{By, TaskId},
};

use super::{VoiceView, tools};
use crate::view::{Aiden, fixture::Fixture};

/// A `companion` world command.
#[derive(Clone, Debug, PartialEq, Grammar)]
pub enum Script {
	/// Shows Companion as her keys do.
	#[op("companion open")]
	Open,
	/// Closes Companion.
	#[op("companion close")]
	Close,
	/// Starts a new conversation.
	#[op("companion new")]
	New,
	/// Pastes a clipboard into Companion's field, opening her first.
	///
	/// She opens with the keys unless her field already takes the paste
	/// ([`super::attach`]).
	#[op("companion paste {clip...}")]
	Paste(Clip),
	/// Asks a question as typed, under way.
	#[op("companion ask {text...}")]
	Ask(String),
	/// Asks a question as typed that omp has not started.
	#[op("companion queue {text...}")]
	Queue(String),
	/// Streams the answer so far of the turn under way.
	#[op("companion stream {markdown...}")]
	Stream(String),
	/// Answers the turn under way, ending it.
	#[op("companion reply {markdown...}")]
	Reply(String),
	/// Records a tool call on the turn under way.
	#[op("companion step {state} {label...}")]
	Step {
		/// How far it got.
		state: StepState,
		/// What the step does.
		label: String,
	},
	/// Records a command line her Lua ran on the turn under way.
	#[op("companion command {state} {line...}")]
	Command {
		/// How far it got.
		state: StepState,
		/// The command line.
		line:  String,
	},
	/// Fails the turn under way, else the question waiting.
	#[op("companion fail {message...}")]
	Fail(String),
	/// Runs one of Companion's Aiden tools in this window with JSON arguments.
	///
	/// No arguments are `{}`. `state.companion.last_tool` holds the answer;
	/// pending calls settle before the command does.
	#[op("companion tool {name} {args...}")]
	Tool(String, Json),
	/// Runs Companion's `lua` tool and shows its output in a turn.
	#[op("companion lua {code...}")]
	Lua(String),
	/// Shows the realtime voice in a phase at a level (0–1, default 0).
	#[op("companion voice {phase} [{level}]")]
	Voice(Phase, Option<f32>),
	/// Turns the realtime voice off.
	#[op("companion voice off")]
	VoiceOff,
	/// Shows what the realtime voice heard the user say.
	#[op("companion heard {text...}")]
	Heard(String),
	/// Shows what the realtime voice said.
	#[op("companion said {text...}")]
	Said(String),
	/// Sets the last tool answer to what a question asked now would carry.
	#[op("companion context")]
	Context,
	/// Shows the last tool answer or queued canvas request in a turn,
	/// requiring that it contains the text when one is given.
	///
	/// Fails when no answer exists or the text is absent.
	#[op("companion last [{contains}]")]
	Last(Option<String>),
	/// Requires that the last tool answer exists and is no error.
	///
	/// A scenario's assertion after `companion lua`, whose own errors only show in
	/// the card.
	#[op("companion ok")]
	Ok,
	/// Creates a scheduled task from its Lua API JSON spec.
	#[op("companion task add {spec...}")]
	TaskAdd(Json),
	/// Fires a scheduled task's check or model turn.
	#[op("companion task fire {id}")]
	TaskFire(u32),
	/// Settles a simulated task turn with its answer.
	#[op("companion task run {id} {text...}")]
	TaskRun(u32, String),
	/// Fails a simulated task turn with its error.
	#[op("companion task fail {id} {error...}")]
	TaskFail(u32, String),
	/// Delivers a simulated shell completion event to scheduled tasks.
	#[op("companion task event command_finished {pane} {status} {line...}")]
	TaskEvent(u64, i32, String),
	/// Loads what omp kept from before this window, for Companion blocks.
	///
	/// The file is a JSON array of omp's messages, as its `get_messages`
	/// answers ([`super::block`]).
	#[op("companion history {file}")]
	History(Fixture),
}

/// What `companion paste` puts on the clipboard.
#[derive(Clone, Debug, PartialEq, Eq, Grammar)]
pub enum Clip {
	/// Text.
	#[op("text {text...}")]
	Text(String),
	/// A gray bitmap of a size.
	#[op("image {width} {height}")]
	Image(u32, u32),
	/// A file.
	#[op("file {path}")]
	File(String),
}

impl Clip {
	/// The clipboard holding it.
	fn data(&self) -> ClipboardData {
		match self {
			Self::Text(text) => ClipboardData { text: Some(text.clone()), ..ClipboardData::default() },
			Self::Image(width, height) => ClipboardData {
				image: Some(aiden_window::Image {
					width:    *width,
					height:   *height,
					scale:    1.0,
					pixels:   Arc::from(vec![
						Rgba8::new(128, 128, 128, 255);
						*width as usize * *height as usize
					]),
					template: false,
				}),
				..ClipboardData::default()
			},
			Self::File(path) => {
				ClipboardData { files: vec![PathBuf::from(path)], ..ClipboardData::default() }
			},
		}
	}
}

/// How far a `companion step` or `companion command` got.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Grammar)]
pub enum StepState {
	/// Running.
	#[op("run")]
	Run,
	/// Done.
	#[op("ok")]
	Ok,
	/// Failed.
	#[op("bad")]
	Bad,
}

impl StepState {
	/// The tool call state it shows.
	const fn tool(self) -> ToolState {
		match self {
			Self::Run => ToolState::Running,
			Self::Ok => ToolState::Done,
			Self::Bad => ToolState::Failed,
		}
	}
}

/// A realtime voice phase, as omp names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Grammar)]
pub enum Phase {
	/// Connecting.
	#[op("connecting")]
	Connecting,
	/// Listening to the user.
	#[op("listening")]
	Listening,
	/// Speaking.
	#[op("speaking")]
	Speaking,
	/// Working on what it heard.
	#[op("working")]
	Working,
	/// Muted.
	#[op("muted")]
	Muted,
	/// Failed.
	#[op("error")]
	Error,
}

/// A JSON value at the end of a line: the words as written, even unquoted
/// (`companion tool arrange {"rest":"keep"}`); none read as `{}`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Json(pub Value);

impl FromStr for Json {
	type Err = String;

	fn from_str(text: &str) -> Result<Self, String> {
		serde_json::from_str(text)
			.map(Self)
			.map_err(|e| e.to_string())
	}
}

impl fmt::Display for Json {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		fmt::Display::fmt(&self.0, f)
	}
}

impl Arg for Json {
	fn from_rest(tokens: &[Token]) -> Result<Self, String> {
		if tokens.is_empty() {
			return Ok(Self(Value::Object(serde_json::Map::new())));
		}
		let texts: Vec<&str> = tokens.iter().map(|t| t.text.as_str()).collect();
		texts.join(" ").parse()
	}

	/// One token, quoted when the JSON has spaces, so it reads back as written;
	/// nothing for `{}`.
	fn spell_rest(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		if self.0.as_object().is_some_and(serde_json::Map::is_empty) {
			return Ok(());
		}
		grammar::word(f, &self.to_string())
	}
}

impl Script {
	/// Puts the state in place.
	///
	/// # Errors
	/// `companion last` fails when no answer exists or its required text is absent.
	pub fn run(&self, app: &mut Aiden) -> Result<Settle<Aiden>, CommandError> {
		match self {
			Self::TaskAdd(spec) => {
				let id =
					super::tasks::add(app, spec.0.clone(), By::User).map_err(CommandError::Failed)?;
				app.companion.last = Some(Answer::ok(id.0.to_string()));
			},
			Self::TaskFire(id) => super::tasks::run_now(app, TaskId(*id)),
			Self::TaskRun(id, text) | Self::TaskFail(id, text) => {
				let id = TaskId(*id);
				if !app
					.companion
					.turns
					.iter()
					.any(|t| t.task == Some(id) && !t.done)
				{
					super::apply(app, Event::Started(Origin::Task(id)));
				}
				let failed = matches!(self, Self::TaskFail(..));
				super::apply(
					app,
					Event::Done(
						Origin::Task(id),
						if failed { String::new() } else { text.clone() },
						failed.then(|| text.clone()),
					),
				);
			},
			Self::TaskEvent(pane, status, line) => {
				super::tasks::events(app, &[crate::plugins::Event::CommandFinished {
					pane:    *pane,
					status:  *status,
					line:    line.clone(),
					took_ms: 1200,
				}]);
			},
			Self::Paste(clip) => {
				if !super::attach::takes_paste(app) {
					super::open(app);
				}
				super::attach::paste(app, clip.data());
			},
			Self::Open => super::open(app),
			Self::Close => super::close(app),
			Self::New => super::new_conversation(app),
			Self::Ask(text) => {
				app.ui.set_input_value(app.companion.input(&app.ui), text);
				super::submit(app);
				if !app.companion.turns.iter().any(|t| t.started && !t.done) {
					super::apply(app, Event::Started(Origin::User));
				}
			},
			Self::Queue(text) => {
				app.ui.set_input_value(app.companion.input(&app.ui), text);
				super::submit(app);
			},
			Self::Stream(text) => super::apply(app, Event::Reply(text.clone())),
			Self::Reply(text) => {
				super::apply(app, Event::Started(Origin::User));
				super::apply(app, Event::Done(Origin::User, text.clone(), None));
			},
			Self::Fail(error) => {
				super::apply(app, Event::Done(Origin::User, String::new(), Some(error.clone())));
			},
			Self::Step { state, label } | Self::Command { state, line: label } => {
				super::record(app, super::Step {
					id:      format!("step-{label}"),
					label:   label.clone(),
					state:   state.tool(),
					command: matches!(self, Self::Command { .. }),
				});
			},
			Self::Lua(code) => {
				if app.companion.world.is_none() {
					super::push(app, super::Turn::new(super::Kind::Asked, code.clone()));
					super::apply(app, Event::Started(Origin::User));
				}
				let args = Json(serde_json::json!({ "code": code }));
				let settle = Self::Tool(String::from("lua"), args).run(app)?;
				if app.companion.world.is_none()
					&& let Some(answer) = app.companion.last.clone()
				{
					super::apply(app, Event::Done(Origin::User, literal(&answer.text), None));
					super::sync(app);
				}
				return Ok(settle);
			},
			Self::Tool(name, args) => {
				// Advance pending calls until they answer.
				let outcome = app.companion.world.take().map_or_else(
					|| {
						let call = Call {
							id:     String::from("world"),
							name:   name.clone(),
							args:   args.0.clone(),
							origin: Origin::User,
						};
						tools::run(app, &call)
					},
					tools::Outcome::Wait,
				);
				let answer = match outcome {
					tools::Outcome::Now(answer) => Some(answer),
					tools::Outcome::Wait(mut wait) => {
						let answer = wait.step(app, Instant::now());
						if answer.is_none() {
							app.companion.world = Some(wait);
							// World calls start outside Aiden::poll; arm window/plugin
							// callbacks before waiting, even when no shell wake
							// arrives.
							app.poll();
							return Ok(Settle::Retry(waited));
						}
						answer
					},
				};
				app.companion.last = answer;
			},
			Self::Voice(phase, level) => {
				let level = level.unwrap_or(0.0);
				app.companion.voice = VoiceView { on: true, phase: phase.to_string(), level };
				super::show_level(app, level.min(1.0));
			},
			Self::VoiceOff => {
				app.companion.voice = VoiceView::default();
				super::show_level(app, 0.0);
			},
			Self::Heard(text) => super::apply_voice(app, Voice::Heard(text.clone(), true)),
			Self::Said(text) => super::apply_voice(app, Voice::Said(text.clone(), true)),
			Self::Ok => {
				let answer = app
					.companion
					.last
					.as_ref()
					.ok_or_else(|| CommandError::Failed(String::from("companion ok: no answer")))?;
				if answer.error {
					return Err(CommandError::Failed(format!("companion ok: {}", answer.text)));
				}
			},
			Self::Last(contains) => {
				let answer = app
					.companion
					.last
					.clone()
					.ok_or_else(|| CommandError::Failed(String::from("companion last: no answer")))?;
				if let Some(contains) = contains
					&& !answer.text.contains(contains)
				{
					return Err(CommandError::Failed(format!(
						"companion last: answer does not contain {contains:?}; answer was {:?}",
						answer.text,
					)));
				}
				if super::current(app).is_none() {
					super::push(
						app,
						super::Turn::new(super::Kind::Asked, String::from("Last tool result")),
					);
					super::apply(app, Event::Started(Origin::Action));
				}
				super::apply(app, Event::Done(Origin::Action, literal(&answer.text), None));
				super::open(app);
			},
			Self::Context => {
				let target = app.companion.target.or_else(|| app.session.focus_id());
				app.companion.last = Some(Answer::ok(tools::context(app, target)));
			},
			Self::History(file) => {
				let failed = |why: String| CommandError::Failed(format!("companion history {file}: {why}"));
				let text = std::fs::read_to_string(file.path()).map_err(|e| failed(e.to_string()))?;
				let messages: Vec<Value> =
					serde_json::from_str(&text).map_err(|e| failed(e.to_string()))?;
				let exchanges = aiden_companion::history::exchanges(&messages, super::tool_label);
				app.companion.past = super::Past::Loading;
				super::apply(app, Event::History(Ok(exchanges)));
			},
		}
		super::sync(app);
		Ok(Settle::After(350.0))
	}
}

/// Preserves raw Lua output when the headless card renders Markdown.
fn literal(text: &str) -> String {
	let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
	let fence = "`".repeat(longest.max(2) + 1);
	format!("{fence}text\n{text}\n{fence}")
}

/// Whether a `companion tool` wait has something to do (type or answer).
fn waited(app: &Aiden) -> bool {
	app.companion
		.world
		.as_ref()
		.is_none_or(|wait| wait.due(app, Instant::now()))
}

#[cfg(test)]
mod tests {
	use super::{Json, Script, StepState, literal};

	#[test]
	fn last_shows_new_context_after_the_previous_turn_completed() {
		use crate::{session::Session, settings::Settings, view::Aiden};

		let mut app = Aiden::new(Session::new(Settings::default(), std::env::temp_dir(), true));
		Script::Ask(String::from("a question"))
			.run(&mut app)
			.unwrap();
		Script::Reply(String::from("previous answer"))
			.run(&mut app)
			.unwrap();
		Script::Context.run(&mut app).unwrap();
		Script::Last(Some(String::from("Window outline")))
			.run(&mut app)
			.unwrap();
		let turn = app.companion.turns.last().unwrap();
		assert!(turn.reply.contains("Window outline"));
		assert!(!turn.reply.contains("previous answer"));
	}

	#[test]
	fn lua_output_preserves_lines_and_cannot_close_its_display_fence() {
		let output = "hello\n→ 42\n```\nstack traceback:\nlua#3:1";
		assert_eq!(literal(output), format!("````text\n{output}\n````"));
		assert_eq!(literal("plain"), "```text\nplain\n```");
	}

	#[test]
	fn scenario_spellings_read_and_spell_back() {
		for line in [
			"companion open",
			"companion paste text \"now?\"",
			"companion paste image 1280 800",
			"companion paste file \"/Users/demo/Movies/launch.mov\"",
			"companion ask why did my build fail?",
			"companion fail No API key",
			"companion command run \"/bin/sh -c find '~/Aiden' -name '*.json'\"",
			"companion tool lua {\"code\":\"local rows = cx.actions:list('new tab'); return rows\"}",
			"companion tool canvas_read {}",
			"companion voice listening 0.55",
			"companion voice off",
			"companion task add {\"title\":\"Build\",\"when\":\"every 30m\"}",
			"companion task run 1 HEARTBEAT_OK",
			"companion task event command_finished 3 1 \"cargo build\"",
			"companion last \"tab 3 of 3 \\\"goldens\\\"\"",
			"companion last",
		] {
			let script: Script = line.parse().unwrap_or_else(|e| panic!("{line}: {e}"));
			assert_eq!(script.to_string().parse::<Script>(), Ok(script), "{line}");
		}
		assert_eq!(
			"companion step ok Read the zsh block".parse(),
			Ok(Script::Step { state: StepState::Ok, label: String::from("Read the zsh block") })
		);
		assert_eq!(
			"companion tool canvas_read".parse(),
			Ok(Script::Tool(String::from("canvas_read"), Json(serde_json::json!({}))))
		);
	}
}
