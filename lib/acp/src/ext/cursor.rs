//! Cursor's ACP extension methods (`agent acp`, documented at
//! <https://cursor.com/docs/cli/acp>).
//!
//! - Blocking requests the agent waits on: [`ASK_QUESTION`] (multiple-choice
//!   questions, answered with [`AskOutcome::to_result`]) and [`CREATE_PLAN`]
//!   (plan approval, answered with [`PlanOutcome::to_result`]).
//! - Notifications to show: [`UPDATE_TODOS`], [`TASK`] (a subagent ran) and
//!   [`GENERATE_IMAGE`].
//!
//! Parsing is lenient: unknown todo states read as pending, missing optional
//! fields as empty; only a missing `toolCallId` (or plan, or every question)
//! fails.

use serde_json::{Map, Value, json};

use super::text;

/// `cursor/ask_question` (blocking request).
pub const ASK_QUESTION: &str = "cursor/ask_question";
/// `cursor/create_plan` (blocking request).
pub const CREATE_PLAN: &str = "cursor/create_plan";
/// `cursor/update_todos` (notification).
pub const UPDATE_TODOS: &str = "cursor/update_todos";
/// `cursor/task` (notification).
pub const TASK: &str = "cursor/task";
/// `cursor/generate_image` (notification).
pub const GENERATE_IMAGE: &str = "cursor/generate_image";

/// `cursor/ask_question`: multiple-choice questions the agent waits on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AskQuestion {
	/// The tool call that asks.
	pub tool_call_id: String,
	/// A heading over the questions.
	pub title:        Option<String>,
	/// What it asks, in order.
	pub questions:    Vec<Question>,
}

/// One question of an [`AskQuestion`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
	/// The question's id, for its [`Answer`].
	pub id:             String,
	/// What it asks.
	pub prompt:         String,
	/// The choices.
	pub options:        Vec<Choice>,
	/// Whether more than one choice may be picked.
	pub allow_multiple: bool,
}

/// One choice of a [`Question`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
	/// The choice's id, for the [`Answer`].
	pub id:    String,
	/// What to show (its id when the agent sent no label).
	pub label: String,
}

impl AskQuestion {
	/// From the request's params; `None` without a `toolCallId` or without a
	/// single well-formed question.
	pub fn parse(params: &Value) -> Option<Self> {
		let questions: Vec<Question> = params
			.get("questions")?
			.as_array()?
			.iter()
			.filter_map(Question::parse)
			.collect();
		if questions.is_empty() {
			return None;
		}
		Some(Self {
			tool_call_id: text(params, "toolCallId")?,
			title: text(params, "title"),
			questions,
		})
	}
}

impl Question {
	/// One entry of `questions`; `None` without an id or a prompt.
	fn parse(question: &Value) -> Option<Self> {
		let options = question
			.get("options")
			.and_then(Value::as_array)
			.into_iter()
			.flatten()
			.filter_map(|option| {
				let id = text(option, "id")?;
				let label = text(option, "label").unwrap_or_else(|| id.clone());
				Some(Choice { id, label })
			})
			.collect();
		Some(Self {
			id: text(question, "id")?,
			prompt: text(question, "prompt")?,
			options,
			allow_multiple: question
				.get("allowMultiple")
				.and_then(Value::as_bool)
				.unwrap_or(false),
		})
	}
}

/// How the user answered an [`AskQuestion`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AskOutcome {
	/// The picks, one entry per answered question.
	Answered(Vec<Answer>),
	/// The user skipped the questions, maybe saying why.
	Skipped(Option<String>),
	/// The user dismissed them (or the turn was cancelled).
	Cancelled,
}

/// The picks for one [`Question`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
	/// The [`Question::id`].
	pub question_id: String,
	/// The picked [`Choice::id`]s.
	pub option_ids:  Vec<String>,
}

impl AskOutcome {
	/// The `cursor/ask_question` result: `{outcome: {outcome: "answered",
	/// answers: [{questionId, selectedOptionIds}]}}`, `{outcome: {outcome:
	/// "skipped", reason?}}` or `{outcome: {outcome: "cancelled"}}`.
	pub fn to_result(&self) -> Value {
		let outcome = match self {
			Self::Answered(answers) => {
				let answers: Vec<Value> = answers
					.iter()
					.map(|answer| {
						json!({
							"questionId": answer.question_id,
							"selectedOptionIds": answer.option_ids,
						})
					})
					.collect();
				json!({ "outcome": "answered", "answers": answers })
			},
			Self::Skipped(reason) => with_reason("skipped", reason.as_deref()),
			Self::Cancelled => json!({ "outcome": "cancelled" }),
		};
		json!({ "outcome": outcome })
	}
}

/// `cursor/create_plan`: a plan the agent waits to have approved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreatePlan {
	/// The tool call that proposes it.
	pub tool_call_id: String,
	/// The plan's name.
	pub name:         Option<String>,
	/// A one-paragraph summary.
	pub overview:     Option<String>,
	/// The full plan, Markdown.
	pub plan:         String,
	/// Its steps.
	pub todos:        Vec<Todo>,
	/// Its steps grouped into named phases (larger plans); empty when the
	/// agent sent none.
	pub phases:       Vec<Phase>,
}

/// A named group of a [`CreatePlan`]'s steps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Phase {
	/// The phase's name.
	pub name:  String,
	/// Its steps.
	pub todos: Vec<Todo>,
}

impl CreatePlan {
	/// From the request's params; `None` without a `toolCallId` or a `plan`.
	pub fn parse(params: &Value) -> Option<Self> {
		let phases = params
			.get("phases")
			.and_then(Value::as_array)
			.into_iter()
			.flatten()
			.map(|phase| Phase { name: text(phase, "name").unwrap_or_default(), todos: todos(phase) })
			.collect();
		Some(Self {
			tool_call_id: text(params, "toolCallId")?,
			name: text(params, "name"),
			overview: text(params, "overview"),
			plan: text(params, "plan")?,
			todos: todos(params),
			phases,
		})
	}
}

/// How the user decided on a [`CreatePlan`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanOutcome {
	/// Go ahead with it.
	Accepted,
	/// Revise it, maybe saying how.
	Rejected(Option<String>),
	/// The user dismissed it (or the turn was cancelled).
	Cancelled,
}

impl PlanOutcome {
	/// The `cursor/create_plan` result: `{outcome: {outcome: "accepted"}}`,
	/// `{outcome: {outcome: "rejected", reason?}}` or `{outcome: {outcome:
	/// "cancelled"}}`.
	pub fn to_result(&self) -> Value {
		let outcome = match self {
			Self::Accepted => json!({ "outcome": "accepted" }),
			Self::Rejected(reason) => with_reason("rejected", reason.as_deref()),
			Self::Cancelled => json!({ "outcome": "cancelled" }),
		};
		json!({ "outcome": outcome })
	}
}

/// `{outcome, reason?}`.
fn with_reason(outcome: &str, reason: Option<&str>) -> Value {
	let mut fields = Map::new();
	fields.insert("outcome".into(), outcome.into());
	if let Some(reason) = reason {
		fields.insert("reason".into(), reason.into());
	}
	Value::Object(fields)
}

/// One step of a plan or todo list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Todo {
	/// The step's id, for merging updates.
	pub id:      String,
	/// What to do.
	pub content: String,
	/// How far it got.
	pub status:  TodoStatus,
}

/// How far a [`Todo`] got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TodoStatus {
	/// Not started (and any state this client doesn't know).
	Pending,
	/// Being worked on.
	InProgress,
	/// Done.
	Completed,
	/// Dropped.
	Cancelled,
}

impl TodoStatus {
	/// From the wire string; unknown states read as [`Self::Pending`].
	fn parse(status: Option<&str>) -> Self {
		match status {
			Some("in_progress") => Self::InProgress,
			Some("completed") => Self::Completed,
			Some("cancelled" | "canceled") => Self::Cancelled,
			_ => Self::Pending,
		}
	}
}

/// The well-formed entries of `value.todos` (with an id and content).
fn todos(value: &Value) -> Vec<Todo> {
	value
		.get("todos")
		.and_then(Value::as_array)
		.into_iter()
		.flatten()
		.filter_map(|todo| {
			Some(Todo {
				id:      text(todo, "id")?,
				content: text(todo, "content")?,
				status:  TodoStatus::parse(todo.get("status").and_then(Value::as_str)),
			})
		})
		.collect()
}

/// `cursor/update_todos`: the agent's todo list changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateTodos {
	/// The tool call that updates it.
	pub tool_call_id: String,
	/// The todos it sent.
	pub todos:        Vec<Todo>,
	/// Merge them into the list by id (`true`) or replace it.
	pub merge:        bool,
}

impl UpdateTodos {
	/// From the notification's params; `None` without a `toolCallId`.
	pub fn parse(params: &Value) -> Option<Self> {
		Some(Self {
			tool_call_id: text(params, "toolCallId")?,
			todos:        todos(params),
			merge:        params
				.get("merge")
				.and_then(Value::as_bool)
				.unwrap_or(false),
		})
	}
}

/// `cursor/task`: a subagent ran a task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task {
	/// The tool call that launched it.
	pub tool_call_id:  String,
	/// A short description.
	pub description:   String,
	/// What the subagent was asked.
	pub prompt:        String,
	/// Its kind (`explore`, `shell`, a custom name); `None` when unspecified.
	pub subagent_type: Option<String>,
	/// The model it ran on.
	pub model:         Option<String>,
	/// The subagent's id, to resume it.
	pub agent_id:      Option<String>,
	/// How long it ran.
	pub duration_ms:   Option<u64>,
}

impl Task {
	/// From the notification's params; `None` without a `toolCallId`.
	/// `subagentType` is a string or `{custom: name}`.
	pub fn parse(params: &Value) -> Option<Self> {
		let subagent_type = match params.get("subagentType") {
			Some(Value::String(kind)) if kind != "unspecified" => Some(kind.clone()),
			Some(custom @ Value::Object(_)) => text(custom, "custom"),
			_ => None,
		};
		Some(Self {
			tool_call_id: text(params, "toolCallId")?,
			description: text(params, "description").unwrap_or_default(),
			prompt: text(params, "prompt").unwrap_or_default(),
			subagent_type,
			model: text(params, "model"),
			agent_id: text(params, "agentId"),
			duration_ms: params.get("durationMs").and_then(Value::as_u64),
		})
	}
}

/// `cursor/generate_image`: the agent generated an image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GenerateImage {
	/// The tool call that made it.
	pub tool_call_id:          String,
	/// What it shows.
	pub description:           String,
	/// Where the image is written.
	pub file_path:             Option<String>,
	/// The images it started from.
	pub reference_image_paths: Vec<String>,
}

impl GenerateImage {
	/// From the notification's params; `None` without a `toolCallId`.
	pub fn parse(params: &Value) -> Option<Self> {
		Some(Self {
			tool_call_id:          text(params, "toolCallId")?,
			description:           text(params, "description").unwrap_or_default(),
			file_path:             text(params, "filePath"),
			reference_image_paths: params
				.get("referenceImagePaths")
				.and_then(Value::as_array)
				.into_iter()
				.flatten()
				.filter_map(Value::as_str)
				.map(str::to_owned)
				.collect(),
		})
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn ask_question_reads_cursors_example() {
		let params = json!({
			"toolCallId": "call_123",
			"title": "Need input",
			"questions": [
				{ "id": "q1", "prompt": "Which mode should I use?",
					"options": [{ "id": "agent", "label": "Agent" }, { "id": "plan" }],
					"allowMultiple": false },
				{ "prompt": "No id" },
			],
		});
		assert_eq!(
			AskQuestion::parse(&params),
			Some(AskQuestion {
				tool_call_id: "call_123".into(),
				title:        Some("Need input".into()),
				questions:    vec![Question {
					id:             "q1".into(),
					prompt:         "Which mode should I use?".into(),
					options:        vec![Choice { id: "agent".into(), label: "Agent".into() }, Choice {
						id:    "plan".into(),
						label: "plan".into(),
					},],
					allow_multiple: false,
				}],
			})
		);
		assert_eq!(AskQuestion::parse(&json!({ "questions": [] })), None);
		assert_eq!(
			AskQuestion::parse(&json!({ "toolCallId": "c", "questions": [{ "id": "q" }] })),
			None
		);
		assert_eq!(AskQuestion::parse(&json!({ "toolCallId": "c" })), None);
	}

	#[test]
	fn ask_outcomes_have_cursors_response_shapes() {
		let answered = AskOutcome::Answered(vec![Answer {
			question_id: "q1".into(),
			option_ids:  vec!["agent".into(), "plan".into()],
		}]);
		assert_eq!(
			answered.to_result(),
			json!({ "outcome": { "outcome": "answered",
				"answers": [{ "questionId": "q1", "selectedOptionIds": ["agent", "plan"] }] } })
		);
		assert_eq!(
			AskOutcome::Skipped(Some("not now".into())).to_result(),
			json!({ "outcome": { "outcome": "skipped", "reason": "not now" } })
		);
		assert_eq!(
			AskOutcome::Skipped(None).to_result(),
			json!({ "outcome": { "outcome": "skipped" } })
		);
		assert_eq!(
			AskOutcome::Cancelled.to_result(),
			json!({ "outcome": { "outcome": "cancelled" } })
		);
	}

	#[test]
	fn create_plan_reads_cursors_example() {
		let params = json!({
			"toolCallId": "call_124",
			"name": "Refactor tabs layout",
			"overview": "Tighten layout behavior and preserve existing UX.",
			"plan": "1. Inspect current tab sizing logic.\n2. Update layout calculations.",
			"todos": [
				{ "id": "todo-1", "content": "Inspect current tab sizing logic", "status": "completed" },
				{ "id": "todo-2", "content": "Update layout calculations", "status": "in_progress" },
				{ "id": "todo-3", "content": "Verify editor behavior", "status": "blocked" },
				{ "content": "No id", "status": "pending" },
			],
			"isProject": false,
			"phases": [{ "name": "Cleanup", "todos": [
				{ "id": "todo-4", "content": "Delete dead code", "status": "cancelled" },
			] }],
		});
		let plan = CreatePlan::parse(&params).unwrap();
		assert_eq!(plan.tool_call_id, "call_124");
		assert_eq!(plan.name.as_deref(), Some("Refactor tabs layout"));
		assert_eq!(
			plan
				.todos
				.iter()
				.map(|todo| (todo.id.as_str(), todo.status))
				.collect::<Vec<_>>(),
			[
				("todo-1", TodoStatus::Completed),
				("todo-2", TodoStatus::InProgress),
				("todo-3", TodoStatus::Pending),
			]
		);
		assert_eq!(plan.phases, [Phase {
			name:  "Cleanup".into(),
			todos: vec![Todo {
				id:      "todo-4".into(),
				content: "Delete dead code".into(),
				status:  TodoStatus::Cancelled,
			}],
		}]);

		let bare = CreatePlan::parse(&json!({ "toolCallId": "c", "plan": "Do it." })).unwrap();
		assert!(bare.todos.is_empty() && bare.phases.is_empty() && bare.name.is_none());
		assert_eq!(CreatePlan::parse(&json!({ "toolCallId": "c", "todos": [] })), None);
		assert_eq!(CreatePlan::parse(&json!({ "plan": "Do it." })), None);
	}

	#[test]
	fn plan_outcomes_have_cursors_response_shapes() {
		assert_eq!(
			PlanOutcome::Accepted.to_result(),
			json!({ "outcome": { "outcome": "accepted" } })
		);
		assert_eq!(
			PlanOutcome::Rejected(Some("split step 2".into())).to_result(),
			json!({ "outcome": { "outcome": "rejected", "reason": "split step 2" } })
		);
		assert_eq!(
			PlanOutcome::Rejected(None).to_result(),
			json!({ "outcome": { "outcome": "rejected" } })
		);
		assert_eq!(
			PlanOutcome::Cancelled.to_result(),
			json!({ "outcome": { "outcome": "cancelled" } })
		);
	}

	#[test]
	fn update_todos_reads_cursors_example() {
		let params = json!({
			"toolCallId": "call_125",
			"todos": [
				{ "id": "1", "content": "Set up project structure", "status": "completed" },
				{ "id": "2", "content": "Add authentication", "status": "in_progress" },
				{ "id": "3", "content": "Write unit tests", "status": "pending" },
			],
			"merge": true,
		});
		let update = UpdateTodos::parse(&params).unwrap();
		assert_eq!(
			(update.tool_call_id.as_str(), update.merge, update.todos.len()),
			("call_125", true, 3)
		);
		assert_eq!(update.todos[1].status, TodoStatus::InProgress);

		let replace = UpdateTodos::parse(&json!({ "toolCallId": "c" })).unwrap();
		assert!(!replace.merge && replace.todos.is_empty());
		assert_eq!(UpdateTodos::parse(&json!({ "todos": [], "merge": true })), None);
	}

	#[test]
	fn task_reads_plain_and_custom_subagent_types() {
		let params = json!({
			"toolCallId": "call_126",
			"description": "Explore codebase",
			"prompt": "Find where authentication is handled and report the file paths.",
			"subagentType": "explore",
			"agentId": "agent-9",
			"durationMs": 4200,
		});
		assert_eq!(
			Task::parse(&params),
			Some(Task {
				tool_call_id:  "call_126".into(),
				description:   "Explore codebase".into(),
				prompt:        "Find where authentication is handled and report the file paths.".into(),
				subagent_type: Some("explore".into()),
				model:         None,
				agent_id:      Some("agent-9".into()),
				duration_ms:   Some(4200),
			})
		);
		let custom = json!({ "toolCallId": "c", "subagentType": { "custom": "reviewer" } });
		assert_eq!(Task::parse(&custom).unwrap().subagent_type.as_deref(), Some("reviewer"));
		let unspecified = json!({ "toolCallId": "c", "subagentType": "unspecified" });
		assert_eq!(Task::parse(&unspecified).unwrap().subagent_type, None);
		assert_eq!(Task::parse(&json!({ "description": "x" })), None);
	}

	#[test]
	fn generate_image_reads_cursors_example() {
		let params = json!({
			"toolCallId": "call_127",
			"description": "Minimal flat app icon for a note-taking app",
			"filePath": "/tmp/icon.png",
			"referenceImagePaths": ["/tmp/reference.png", 3],
		});
		assert_eq!(
			GenerateImage::parse(&params),
			Some(GenerateImage {
				tool_call_id:          "call_127".into(),
				description:           "Minimal flat app icon for a note-taking app".into(),
				file_path:             Some("/tmp/icon.png".into()),
				reference_image_paths: vec!["/tmp/reference.png".into()],
			})
		);
		let bare = GenerateImage::parse(&json!({ "toolCallId": "c" })).unwrap();
		assert!(bare.file_path.is_none() && bare.reference_image_paths.is_empty());
		assert_eq!(GenerateImage::parse(&json!(null)), None);
	}
}
