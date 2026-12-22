//! [`Ask`]: the exchange as both front ends draw it, folded from omp's
//! frames and the user's answers.
//!
//! [`Ask::entries`] is what stays: the user's lines, the model's questions,
//! proposals and reply. They only grow at the end, or change in place (a
//! proposal taken), so a front end may draw each once it is done. What omp
//! does on the way there (its reasoning, its tools, text it writes before
//! handing the turn back) is [`Ask::live`]: one line's worth that each
//! stretch of work starts over and nothing keeps.

use std::time::Instant;

use serde_json::{Value, json};

use crate::{
	docs,
	drive::{self, Drive},
};

/// One block of the exchange, in the order it happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
	/// The question, typed into the pane after a bare `?`.
	Prompt(String),
	/// The model's question.
	Asked(String),
	/// The user's answer to it.
	Answer(String),
	/// A command the model proposed.
	Proposal(Proposal),
	/// What the user wanted changed in the proposal before it.
	Change(String),
	/// The model's answer.
	Reply(String),
	/// Why the exchange failed.
	Failed(String),
	/// The user stopped omp mid-work.
	Stopped,
}

/// A tool the model ran (`read`, `grep`, `glob`, `docs`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
	/// omp's call id.
	pub id:     String,
	/// The tool.
	pub name:   String,
	/// Why the model ran it, in its words.
	pub intent: String,
	/// What it ran on: a path, a pattern, a query or a page.
	pub target: String,
	/// Where it stands.
	pub state:  StepState,
}

/// Where a [`Step`] stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepState {
	/// Running.
	Running,
	/// Done.
	Done,
	/// Failed.
	Failed,
}

/// What omp does in the current stretch of work, between the user's turns.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Live {
	/// Its reasoning so far, blocks joined by a space (front ends show the
	/// tail).
	pub thought: String,
	/// The text it wrote last outside `drive`: the reply when it ends the
	/// turn without one.
	pub text:    String,
	/// What streams now.
	pub stream:  Option<Stream>,
	/// The tools it ran, in order.
	pub steps:   Vec<Step>,
}

/// What a [`Live`] streams.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stream {
	/// Reasoning, into [`Live::thought`].
	Thought,
	/// Text, into [`Live::text`].
	Text,
}

/// What omp is doing now, by what the user would care about most.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doing<'a> {
	/// Running a tool.
	Step(&'a Step),
	/// Reasoning.
	Thinking,
	/// Writing text.
	Writing,
	/// Waiting for the model.
	Waiting,
}

impl Live {
	/// What omp is doing now: a running tool before what streams, as the
	/// model waits on it.
	pub fn doing(&self) -> Doing<'_> {
		if let Some(step) = self
			.steps
			.iter()
			.rev()
			.find(|step| step.state == StepState::Running)
		{
			return Doing::Step(step);
		}
		match self.stream {
			Some(Stream::Thought) => Doing::Thinking,
			Some(Stream::Text) => Doing::Writing,
			None => Doing::Waiting,
		}
	}

	/// Applies a streamed assistant event.
	fn update(&mut self, event: &Value) {
		let delta = event
			.get("delta")
			.and_then(Value::as_str)
			.unwrap_or_default();
		match event
			.get("type")
			.and_then(Value::as_str)
			.unwrap_or_default()
		{
			"thinking_start" => self.open(Stream::Thought),
			"thinking_delta" => {
				if self.stream != Some(Stream::Thought) {
					self.open(Stream::Thought);
				}
				self.thought.push_str(delta);
			},
			"text_start" => self.open(Stream::Text),
			"text_delta" => {
				if self.stream != Some(Stream::Text) {
					self.open(Stream::Text);
				}
				self.text.push_str(delta);
			},
			"thinking_end" | "text_end" => self.stream = None,
			_ => {},
		}
	}

	/// Starts streaming `stream`: a thought goes on after the last one, a
	/// text starts over.
	fn open(&mut self, stream: Stream) {
		match stream {
			Stream::Thought => {
				if !self.thought.trim_end().is_empty() {
					self.thought.push(' ');
				}
			},
			Stream::Text => self.text.clear(),
		}
		self.stream = Some(stream);
	}
}

/// A proposed command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proposal {
	/// The command line.
	pub command: String,
	/// What it does.
	pub why:     String,
	/// What the user did with it.
	pub state:   Verdict,
}

/// What the user did with a [`Proposal`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
	/// Nothing yet.
	Open,
	/// Took it.
	Used,
	/// Asked for a change.
	Revised,
	/// Left without it.
	Dismissed,
}

/// What the exchange waits for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
	/// The question (a bare `?`).
	Prompting,
	/// omp, working.
	Working,
	/// The user's answer to the model's question, for `drive` call `call`.
	Answering {
		/// The call the answer goes to.
		call: String,
	},
	/// The user's verdict on the proposal at entry `at`: taken, or a change
	/// for `drive` call `call`.
	Deciding {
		/// The call a change goes to.
		call: String,
		/// The proposal's entry.
		at:   usize,
	},
	/// Nothing: it is over.
	Over(End),
}

/// How an exchange ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
	/// The user took this command.
	Used(String),
	/// The model answered.
	Replied,
	/// The user left.
	Dismissed,
	/// omp failed (the last entry says why).
	Failed,
}

/// The exchange.
#[derive(Debug)]
pub struct Ask {
	/// What stays of it, in order.
	pub entries: Vec<Entry>,
	/// What it waits for.
	pub phase:   Phase,
	/// The model answering, once its first message names it.
	pub model:   Option<String>,
	/// When omp's current stretch of work started.
	pub since:   Instant,
	/// What omp does in that stretch; drawn only while [`Phase::Working`].
	pub live:    Live,
	/// The id of the prompt in flight.
	prompt:      Option<String>,
}

impl Ask {
	/// An exchange waiting for its question.
	pub fn new() -> Self {
		Self {
			entries: Vec::new(),
			phase:   Phase::Prompting,
			model:   None,
			since:   Instant::now(),
			live:    Live::default(),
			prompt:  None,
		}
	}

	/// Asks `question`, typed into the pane when `shown` (the shell's line
	/// shows one it had): the `prompt` frame for omp.
	pub fn prompt(&mut self, question: &str, shown: bool) -> Value {
		if shown {
			self.entries.push(Entry::Prompt(question.to_owned()));
		}
		self.work();
		let id = String::from("ask");
		self.prompt = Some(id.clone());
		json!({ "id": id, "type": "prompt", "message": question })
	}

	/// Whether it is over.
	pub const fn over(&self) -> bool {
		matches!(self.phase, Phase::Over(_))
	}

	/// The user submitted `text` from the field: the question, an answer, a
	/// change, or (empty, on a proposal) taking it. The frame for omp, if
	/// any.
	pub fn submit(&mut self, text: &str) -> Option<Value> {
		let text = text.trim();
		match self.phase.clone() {
			Phase::Prompting if !text.is_empty() => Some(self.prompt(text, true)),
			Phase::Answering { call } if !text.is_empty() => {
				self.entries.push(Entry::Answer(text.to_owned()));
				self.work();
				Some(result(&call, &format!("The user answered: {text}"), false))
			},
			Phase::Deciding { at, .. } if text.is_empty() => {
				let command = self.verdict(at, Verdict::Used);
				self.phase = Phase::Over(End::Used(command));
				None
			},
			Phase::Deciding { call, at } => {
				self.verdict(at, Verdict::Revised);
				self.entries.push(Entry::Change(text.to_owned()));
				self.work();
				Some(result(
					&call,
					&format!("The user did not take it and asks for this instead: {text}"),
					false,
				))
			},
			_ => None,
		}
	}

	/// The user left.
	pub fn dismiss(&mut self) {
		match self.phase {
			Phase::Deciding { at, .. } => {
				self.verdict(at, Verdict::Dismissed);
			},
			Phase::Working => self.entries.push(Entry::Stopped),
			_ => {},
		}
		self.phase = Phase::Over(End::Dismissed);
	}

	/// The exchange failed: `why` closes it, unless it is over already.
	pub fn fail(&mut self, why: impl Into<String>) {
		if self.over() {
			return;
		}
		self.entries.push(Entry::Failed(why.into()));
		self.phase = Phase::Over(End::Failed);
	}

	/// Applies a frame of omp's: the frame to answer it with, if any.
	pub fn frame(&mut self, frame: &Value) -> Option<Value> {
		match frame.get("type").and_then(Value::as_str)? {
			"message_start" => {
				if frame.pointer("/message/role").and_then(Value::as_str) == Some("assistant")
					&& let Some(model) = frame.pointer("/message/model").and_then(Value::as_str)
				{
					self.model = Some(model.to_owned());
				}
				None
			},
			"message_update" => {
				self.live.update(frame.get("assistantMessageEvent")?);
				None
			},
			"tool_execution_start" => {
				let name = str_of(frame, "toolName");
				if name != drive::NAME {
					let args = frame.get("args");
					let target = ["pattern", "path", "query", "page"]
						.iter()
						.find_map(|key| args?.get(key)?.as_str())
						.unwrap_or_default()
						.to_owned();
					self.live.steps.push(Step {
						id: str_of(frame, "toolCallId"),
						intent: str_of(frame, "intent"),
						name,
						target,
						state: StepState::Running,
					});
				}
				None
			},
			"tool_execution_end" => {
				let id = frame.get("toolCallId").and_then(Value::as_str);
				let failed = frame.get("isError").and_then(Value::as_bool) == Some(true);
				if let Some(step) = self
					.live
					.steps
					.iter_mut()
					.rev()
					.find(|step| Some(step.id.as_str()) == id)
				{
					step.state = if failed {
						StepState::Failed
					} else {
						StepState::Done
					};
				}
				None
			},
			"host_tool_call" => self.call(frame),
			"response" => {
				let ok = frame.get("success").and_then(Value::as_bool) == Some(true);
				let ours = frame.get("id").and_then(Value::as_str) == self.prompt.as_deref();
				if !ok {
					let error = frame
						.get("error")
						.and_then(Value::as_str)
						.map_or_else(|| aiden_i18n::tr!("error.refused"), std::borrow::Cow::Borrowed);
					self.fail(error);
				} else if ours
					&& frame.pointer("/data/agentInvoked").and_then(Value::as_bool) == Some(false)
				{
					self.fail(aiden_i18n::tr!("error.ran_command"));
				}
				None
			},
			"prompt_result" => {
				let error = match frame.get("status").and_then(Value::as_str) {
					Some("error") => Some(
						frame
							.pointer("/error/message")
							.and_then(Value::as_str)
							.map_or_else(|| aiden_i18n::tr!("error.failed"), std::borrow::Cow::Borrowed)
							.into_owned(),
					),
					Some("aborted") => Some(String::from(aiden_i18n::tr!("error.stopped"))),
					_ => None,
				};
				self.live.stream = None;
				if let Some(error) = error {
					self.fail(error);
				} else if self.phase == Phase::Working {
					self.unended();
				}
				None
			},
			// Nothing here can answer a dialog an extension opens.
			"extension_ui_request" => {
				let id = frame.get("id")?;
				Some(json!({ "type": "extension_ui_response", "id": id, "cancelled": true }))
			},
			_ => None,
		}
	}

	/// A host tool call: `docs` is answered at once, `drive` hands the turn
	/// back; anything else is an error the model hears.
	fn call(&mut self, frame: &Value) -> Option<Value> {
		let id = str_of(frame, "id");
		let args = frame.get("arguments").unwrap_or(&Value::Null);
		let tool = str_of(frame, "toolName");
		if tool == docs::NAME {
			return Some(match docs::answer(args) {
				Ok(text) => result(&id, &text, false),
				Err(why) => result(&id, &why, true),
			});
		}
		if tool != drive::NAME {
			return Some(result(&id, "No such tool here.", true));
		}
		let drive = match Drive::parse(args) {
			Ok(drive) => drive,
			Err(why) => return Some(result(&id, &why, true)),
		};
		if self.over() {
			return None;
		}
		self.live.stream = None;
		match drive {
			Drive::Ask(question) => {
				self.entries.push(Entry::Asked(question));
				self.phase = Phase::Answering { call: id };
			},
			Drive::Reply(reply) => {
				self.entries.push(Entry::Reply(reply));
				self.phase = Phase::Over(End::Replied);
			},
			Drive::Propose { command, why } => {
				self
					.entries
					.push(Entry::Proposal(Proposal { command, why, state: Verdict::Open }));
				let at = self.entries.len() - 1;
				self.phase = Phase::Deciding { call: id, at };
			},
		}
		None
	}

	/// The turn ended without `drive`: the text the model wrote last is its
	/// reply.
	fn unended(&mut self) {
		let reply = self.live.text.trim();
		if reply.is_empty() {
			self.fail(aiden_i18n::tr!("error.no_answer"));
		} else {
			self.entries.push(Entry::Reply(reply.to_owned()));
			self.phase = Phase::Over(End::Replied);
		}
	}

	/// Records `verdict` on the proposal at `at`: its command.
	fn verdict(&mut self, at: usize, verdict: Verdict) -> String {
		match self.entries.get_mut(at) {
			Some(Entry::Proposal(proposal)) => {
				proposal.state = verdict;
				proposal.command.clone()
			},
			_ => String::new(),
		}
	}

	/// omp works on something from now on, from a clean slate.
	fn work(&mut self) {
		self.phase = Phase::Working;
		self.since = Instant::now();
		self.live = Live::default();
	}
}

/// A `host_tool_result` for call `id`.
fn result(id: &str, text: &str, error: bool) -> Value {
	json!({
		"type": "host_tool_result",
		"id": id,
		"result": { "content": [{ "type": "text", "text": text }], "details": {} },
		"isError": error,
	})
}

/// `frame[key]` as a string, empty when missing.
fn str_of(frame: &Value, key: &str) -> String {
	frame
		.get(key)
		.and_then(Value::as_str)
		.unwrap_or_default()
		.to_owned()
}

#[cfg(test)]
mod tests {
	use super::*;

	fn delta(kind: &str, text: &str) -> Value {
		json!({"type": "message_update", "assistantMessageEvent": {"type": kind, "delta": text}})
	}

	fn drive(id: &str, args: Value) -> Value {
		json!({"type": "host_tool_call", "id": id, "toolName": "drive", "arguments": args})
	}

	#[test]
	fn a_proposal_is_taken_on_an_empty_submit_and_revised_on_a_change() {
		let mut ask = Ask::new();
		ask.prompt("biggest files", false);
		ask.frame(&delta("thinking_delta", "du sorts by size"));
		let propose =
			json!({"action": "propose", "text": "Lists them", "command": "du -a | sort -rn"});
		assert_eq!(ask.frame(&drive("c1", propose.clone())), None);
		assert_eq!(ask.phase, Phase::Deciding { call: "c1".into(), at: 0 });
		assert_eq!(ask.live.stream, None, "the call ends the thought");

		let change = ask
			.submit(" only .rs files ")
			.expect("a change answers the call");
		assert_eq!(change["id"], "c1");
		assert_eq!(change["isError"], false);
		assert!(
			change["result"]["content"][0]["text"]
				.as_str()
				.unwrap()
				.ends_with("only .rs files")
		);
		assert_eq!(ask.phase, Phase::Working);
		assert_eq!(ask.live, Live::default(), "a new stretch of work starts clean");

		ask.frame(&drive("c2", propose));
		assert_eq!(ask.submit(""), None);
		assert_eq!(ask.phase, Phase::Over(End::Used("du -a | sort -rn".into())));
		let verdicts: Vec<Verdict> = ask
			.entries
			.iter()
			.filter_map(|entry| match entry {
				Entry::Proposal(p) => Some(p.state),
				_ => None,
			})
			.collect();
		assert_eq!(verdicts, [Verdict::Revised, Verdict::Used]);
	}

	#[test]
	fn text_without_drive_is_the_reply_and_a_bad_call_is_answered_as_an_error() {
		let mut ask = Ask::new();
		ask.prompt("why?", false);
		let bad = ask.frame(&drive("c1", json!({"action": "propose", "text": "x"})));
		assert_eq!(bad.as_ref().map(|f| &f["isError"]), Some(&json!(true)));
		assert_eq!(ask.phase, Phase::Working);

		ask.frame(&delta("text_delta", "Let me look."));
		ask.frame(&delta("text_end", ""));
		ask.frame(&delta("text_delta", "Because the lockfile drifted."));
		ask.frame(&json!({"type": "prompt_result", "id": "ask", "status": "completed"}));
		assert_eq!(ask.phase, Phase::Over(End::Replied));
		assert_eq!(ask.entries, [Entry::Reply("Because the lockfile drifted.".into())]);
	}

	#[test]
	fn reasoning_and_tools_stay_out_of_the_transcript() {
		let mut ask = Ask::new();
		ask.prompt("why?", false);
		ask.frame(&delta("thinking_delta", "Check the lockfile."));
		ask.frame(&delta("thinking_end", ""));
		ask.frame(&json!({
			"type": "tool_execution_start", "toolCallId": "t1", "toolName": "read",
			"intent": "Reading the lockfile", "args": {"path": "Cargo.lock"},
		}));
		assert!(
			matches!(ask.live.doing(), Doing::Step(step) if step.target == "Cargo.lock"),
			"{:?}",
			ask.live.doing()
		);
		ask.frame(&json!({"type": "tool_execution_end", "toolCallId": "t1", "isError": false}));
		ask.frame(&delta("thinking_delta", "It drifted."));
		assert_eq!(ask.live.doing(), Doing::Thinking);
		assert_eq!(ask.live.thought, "Check the lockfile. It drifted.");
		ask.frame(&delta("text_delta", "It is cached."));
		ask.frame(&drive("c1", json!({"action": "reply", "text": "It is cached."})));
		assert_eq!(ask.entries, [Entry::Reply("It is cached.".into())], "written out once");
	}
}
