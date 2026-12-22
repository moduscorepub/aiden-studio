//! The sign-in sheet (role `omp.overlay.ask`, docked over the composer, as
//! the sign-out confirm): opens when a session
//! request or a prompt fails with `-32000` (or Goose's unconfigured
//! provider) and lists the agent's `authMethods`, the agent's error text
//! under the head. An agent method is answered by `authenticate`; an
//! API-key method first asks for the key in a masked field; a terminal
//! method runs a login program in the foreground. Esc leaves the chat
//! signed out.

use std::{
	fmt,
	path::{Path, PathBuf},
};

use serde_json::Value;
use aiden_acp::{acp, ext::ApiKeyPrompt, launch::Spec};
use aiden_sdk::{Key, Node, ui};

use crate::{
	composer::{Composer, KeyResult},
	history::History,
	msg::Msg,
	overlay::{
		Action, Button, Choice, Effect, Feed, Overlay, Step, actions_row, digit, item_key, moved,
		msg, option_list,
	},
};

/// The sign-in sheet's key.
pub const KEY: &str = "auth";

/// The sign-out confirm's key.
const SIGN_OUT: &str = "signout";

/// How to sign in.
#[derive(Clone, PartialEq, Eq)]
pub enum Method {
	/// `authenticate {methodId}`: the agent signs in itself.
	Agent(acp::AuthMethodId),
	/// `authenticate` with an API key in `_meta` (Gemini `gemini-api-key`,
	/// Codex `api-key`): [`ApiKeyPrompt::params`] shapes the request.
	ApiKey {
		/// The method.
		id:     acp::AuthMethodId,
		/// What the method asks for and how the agent reads the key.
		prompt: ApiKeyPrompt,
		/// The key the sheet's secret field took; empty in a listed entry.
		key:    String,
	},
	/// Run a login program in the foreground with the pane's terminal.
	Terminal {
		/// The program.
		program: PathBuf,
		/// Its arguments.
		args:    Vec<String>,
		/// Environment added on top of the process's.
		env:     Vec<(String, String)>,
	},
}

/// Never prints an API key.
impl fmt::Debug for Method {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Agent(id) => f.debug_tuple("Agent").field(id).finish(),
			Self::ApiKey { id, prompt, key } => f
				.debug_struct("ApiKey")
				.field("id", id)
				.field("prompt", prompt)
				.field(
					"key",
					&if key.is_empty() {
						"<empty>"
					} else {
						"<redacted>"
					},
				)
				.finish(),
			Self::Terminal { program, args, env } => f
				.debug_struct("Terminal")
				.field("program", program)
				.field("args", args)
				.field("env", env)
				.finish(),
		}
	}
}

/// One way to sign in, as the sheet lists it.
#[derive(Clone, Debug)]
pub struct Entry {
	/// Its name.
	pub name:   String,
	/// What it does.
	pub detail: Option<String>,
	/// How it signs in.
	pub method: Method,
}

/// The ways to sign in that `methods` offer.
///
/// - An agent method whose `_meta["api-key"]` is set asks for a key
///   ([`Method::ApiKey`]).
/// - A legacy `_meta["terminal-auth"]` `{command, args, env}` names its own
///   command.
/// - A terminal method, or an agent method carrying Qwen's `_meta{type:
///   "terminal", args, env}`, runs the agent's own `spec` with the method's
///   arguments (a `--flag=value` replacing the spec's `--flag`, as Junie's
///   `--acp=false` does), unless its first argument is the program itself (an
///   absolute path, as Vibe's, or the spec's program): then the arguments are
///   the whole command.
///
/// `methods` may be `initialize`'s methods followed by those a failure
/// carried in `error.data.authMethods` (`ext::error_auth_methods`, Kimi and
/// Qwen): a method whose id is already listed is skipped.
pub fn entries(methods: &[acp::AuthMethod], spec: Option<&Spec>) -> Vec<Entry> {
	methods
		.iter()
		.enumerate()
		.filter(|(i, m)| !methods[..*i].iter().any(|o| o.id() == m.id()))
		.filter_map(|(_, m)| match m {
			acp::AuthMethod::Terminal(t) => {
				let mut env: Vec<(String, String)> =
					t.env.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
				env.sort();
				Some(Entry {
					name:   t.name.clone(),
					detail: t.description.clone(),
					method: terminal(&t.args, env, spec)?,
				})
			},
			acp::AuthMethod::Agent(a) => {
				let method = if let Some(prompt) = ApiKeyPrompt::of(m) {
					Method::ApiKey { id: a.id.clone(), prompt, key: String::new() }
				} else if let Some(meta) = &a.meta
					&& let Some(command) = meta.get("terminal-auth").and_then(legacy)
				{
					command
				} else if let Some(meta) = &a.meta
					&& meta.get("type").and_then(Value::as_str) == Some("terminal")
				{
					// Qwen: an agent method that is really a terminal one.
					terminal(&strings(meta.get("args")), env_of(meta.get("env")), spec)?
				} else {
					Method::Agent(a.id.clone())
				};
				Some(Entry { name: a.name.clone(), detail: a.description.clone(), method })
			},
			_ => None,
		})
		.collect()
}

/// A terminal method with arguments `args` and environment `env`: the
/// whole command when `args[0]` is the program (absolute, or the spec's),
/// else the agent's `spec` with `args` merged in; `None` when it needs a
/// spec there isn't.
fn terminal(args: &[String], env: Vec<(String, String)>, spec: Option<&Spec>) -> Option<Method> {
	let mut full = spec.map_or_default(|s| s.env.clone());
	full.extend(env);
	if let Some((first, rest)) = args.split_first() {
		let path = Path::new(first);
		let own = spec.filter(|s| {
			s.program.as_path() == path
				|| s.program.file_name().and_then(|n| n.to_str()) == Some(first.as_str())
		});
		let program = match own {
			Some(spec) => Some(spec.program.clone()),
			None => path.is_absolute().then(|| path.to_owned()),
		};
		if let Some(program) = program {
			return Some(Method::Terminal { program, args: rest.to_vec(), env: full });
		}
	}
	let spec = spec?;
	Some(Method::Terminal {
		program: spec.program.clone(),
		args:    merged(&spec.args, args),
		env:     full,
	})
}

/// `base` then `extra`, a `--flag=value` in `extra` dropping `--flag` and
/// `--flag=…` from `base`.
fn merged(base: &[String], extra: &[String]) -> Vec<String> {
	/// The `--flag` of `--flag=value`.
	fn flag(arg: &str) -> Option<&str> {
		arg.split_once('=')
			.map(|(flag, _)| flag)
			.filter(|flag| flag.starts_with("--"))
	}
	let replaced: Vec<&str> = extra.iter().filter_map(|a| flag(a)).collect();
	base
		.iter()
		.filter(|a| !replaced.contains(&flag(a).unwrap_or(a.as_str())))
		.chain(extra)
		.cloned()
		.collect()
}

/// The strings of a JSON array.
fn strings(value: Option<&Value>) -> Vec<String> {
	value.and_then(Value::as_array).map_or_default(|a| {
		a.iter()
			.filter_map(Value::as_str)
			.map(str::to_owned)
			.collect()
	})
}

/// The string entries of a JSON object, sorted by name.
fn env_of(value: Option<&Value>) -> Vec<(String, String)> {
	let mut env: Vec<(String, String)> = value.and_then(Value::as_object).map_or_default(|e| {
		e.iter()
			.filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
			.collect()
	});
	env.sort();
	env
}

/// A legacy `terminal-auth` meta entry: `{command, args?, env?}`.
fn legacy(meta: &Value) -> Option<Method> {
	let program = PathBuf::from(meta.get("command")?.as_str()?);
	Some(Method::Terminal { program, args: strings(meta.get("args")), env: env_of(meta.get("env")) })
}

/// The sign-in sheet.
pub struct Auth {
	/// The agent's name.
	agent:    String,
	/// The ways to sign in.
	entries:  Vec<Entry>,
	/// The highlighted one.
	selected: usize,
	/// `authenticate` is in flight.
	waiting:  bool,
	/// Why the last attempt failed.
	error:    Option<String>,
	/// What the agent said when it asked for a sign-in.
	reason:   Option<String>,
	/// The API-key entry whose key is being typed.
	keying:   Option<usize>,
	/// The typed key (shown as bullets).
	key:      Composer,
}

impl Auth {
	/// The sheet for `agent` with these ways to sign in.
	pub fn new(agent: &str, entries: Vec<Entry>) -> Self {
		Self {
			agent: agent.to_owned(),
			entries,
			selected: 0,
			waiting: false,
			error: None,
			reason: None,
			keying: None,
			key: Composer::new(History::default()),
		}
	}

	/// Shows the agent's error `message` (why it wants a sign-in) under the
	/// head.
	pub fn reason(mut self, message: impl Into<String>) -> Self {
		let message = message.into();
		self.reason = (!message.trim().is_empty()).then_some(message);
		self
	}

	/// Lists first, and highlights, an entry `label` that runs `command`
	/// (program, then arguments) in the terminal: Goose's "Run goose
	/// configure" when its provider isn't set up. An empty `command` adds
	/// nothing.
	pub fn configure(mut self, label: impl Into<String>, command: Vec<String>) -> Self {
		let mut parts = command.into_iter();
		let Some(program) = parts.next() else {
			return self;
		};
		let args: Vec<String> = parts.collect();
		let shown = std::iter::once(program.as_str())
			.chain(args.iter().map(String::as_str))
			.collect::<Vec<_>>()
			.join(" ");
		self.entries.insert(0, Entry {
			name:   label.into(),
			detail: Some(aiden_i18n::tr!("overlays_auth.runs_in_the_terminal", command = shown)),
			method: Method::Terminal { program: PathBuf::from(program), args, env: Vec::new() },
		});
		self.selected = 0;
		self
	}

	/// Signs in with entry `index`; an API-key entry asks for the key first.
	fn pick(&mut self, index: usize) -> Step {
		if self.waiting {
			return Step::Stay;
		}
		let Some(entry) = self.entries.get(index) else {
			return Step::Stay;
		};
		self.selected = index;
		self.error = None;
		match &entry.method {
			// The sheet stays with a spinner until the answer comes.
			Method::Agent(_) => {
				self.waiting = true;
				Step::Run(Effect::Authenticate(entry.method.clone()))
			},
			Method::ApiKey { .. } => {
				self.keying = Some(index);
				self.key = Composer::new(History::default());
				Step::Stay
			},
			Method::Terminal { .. } => Step::Finish(Effect::Authenticate(entry.method.clone())),
		}
	}

	/// Enter in the key field: signs in with the typed key.
	fn submit_key(&mut self) -> Step {
		if self.waiting {
			return Step::Stay;
		}
		let key = self.key.text.trim();
		let Some(Entry { method: Method::ApiKey { id, prompt, .. }, .. }) =
			self.keying.and_then(|i| self.entries.get(i))
		else {
			return Step::Stay;
		};
		if key.is_empty() {
			self.error = Some(aiden_i18n::tr!("overlays_auth.paste_the_api_key_first").into_owned());
			return Step::Stay;
		}
		let method =
			Method::ApiKey { id: id.clone(), prompt: prompt.clone(), key: key.to_owned() };
		self.error = None;
		self.waiting = true;
		Step::Run(Effect::Authenticate(method))
	}

	/// Leaves the key field for the list, forgetting the key.
	fn back(&mut self) -> Step {
		if !self.waiting {
			self.keying = None;
			self.key = Composer::new(History::default());
			self.error = None;
		}
		Step::Stay
	}

	/// The key step's body rows for API-key entry `entry`.
	fn key_rows(&self, entry: &Entry, prompt: &ApiKeyPrompt) -> Vec<Node<Msg>> {
		let label = if let Some(provider) = prompt.provider.as_deref() {
			aiden_i18n::tr!(
				"overlays_auth.provider_key",
				method = entry.name.as_str(),
				provider = provider,
			)
		} else {
			aiden_i18n::tr!("overlays_auth.api_key", method = entry.name.as_str())
		};
		let mut rows: Vec<Node<Msg>> = vec![
			ui::text(ui::span(label).style("strong"))
				.key("label")
				.wrap("word")
				.into(),
		];
		if let Some(hint) = prompt.hint.as_deref().filter(|h| !h.trim().is_empty()) {
			rows.push(
				ui::text(ui::span(hint).style("muted"))
					.key("hint")
					.wrap("word")
					.into(),
			);
		}
		rows.push(
			ui::input()
				.key("key")
				.role("omp.ask.input")
				.text("•".repeat(self.key.text.encode_utf16().count()))
				.cursor(self.key.cursor)
				.placeholder(aiden_i18n::tr!("overlays_auth.paste_the_api_key").into_owned())
				.on_edit(|e| msg(KEY, Action::Edit(e.clone())))
				.on_undo(msg(KEY, Action::Undo))
				.into(),
		);
		rows
	}
}

impl Overlay for Auth {
	fn key(&self) -> &str {
		KEY
	}

	fn docked(&self) -> bool {
		true
	}

	fn focus(&self, id: &str) -> Option<String> {
		self.keying.map(|_| format!("{id}.body.key"))
	}

	fn node(&self, id: &str) -> Node<Msg> {
		let mut body = ui::col().gap("md").key("body").child(
			ui::md(aiden_i18n::tr!("overlays_auth.sign_in_to", agent = self.agent.as_str()))
				.key("question")
				.role("omp.ask.question"),
		);
		if let Some(reason) = &self.reason {
			body = body.child(
				ui::text(ui::span(reason.as_str()).style("muted"))
					.key("reason")
					.wrap("word"),
			);
		}
		let keying = self.keying.and_then(|i| {
			let entry = self.entries.get(i)?;
			match &entry.method {
				Method::ApiKey { prompt, .. } => Some((entry, prompt)),
				_ => None,
			}
		});
		if let Some((entry, prompt)) = keying {
			body = body.children(self.key_rows(entry, prompt));
		} else if self.entries.is_empty() {
			body = body.child(
				ui::text(aiden_i18n::tr!(
					"overlays_auth.offers_no_way_to_sign_in_from_here",
					agent = self.agent.as_str()
				))
				.key("none")
				.wrap("word"),
			);
		} else {
			let choices: Vec<Choice> = self
				.entries
				.iter()
				.enumerate()
				.map(|(i, e)| {
					let mut choice = Choice::new(i.to_string(), e.name.clone());
					choice.detail.clone_from(&e.detail);
					choice.icon = Some(match e.method {
						Method::Agent(_) => "user",
						Method::ApiKey { .. } => "key",
						Method::Terminal { .. } => "terminal",
					});
					choice
				})
				.collect();
			let selected = format!("{id}.body.options.{}", self.selected);
			body = body.child(option_list(KEY, &choices, Some(selected)));
		}
		if self.waiting {
			body = body.child(
				ui::row()
					.align("center")
					.gap("sm")
					.key("waiting")
					.child(ui::spinner().key("spinner"))
					.child(
						ui::text(aiden_i18n::tr!("overlays_auth.signing_in").into_owned()).key("label"),
					),
			);
		}
		if let Some(error) = &self.error {
			body = body.child(
				ui::text(error.as_str())
					.key("error")
					.tone("error")
					.wrap("word"),
			);
		}
		let buttons = if keying.is_some() {
			[
				Button {
					act:     "back",
					label:   &aiden_i18n::tr!("overlays_auth.back"),
					keys:    &["escape"],
					hint:    "escape",
					primary: false,
				},
				Button {
					act:     "sign-in",
					label:   &aiden_i18n::tr!("overlays_auth.sign_in"),
					keys:    &["enter"],
					hint:    "enter",
					primary: true,
				},
			]
		} else {
			[
				Button {
					act:     "later",
					label:   &aiden_i18n::tr!("overlays_auth.not_now"),
					keys:    &["escape"],
					hint:    "escape",
					primary: false,
				},
				Button {
					act:     "sign-in",
					label:   &aiden_i18n::tr!("overlays_auth.sign_in"),
					keys:    &["enter"],
					hint:    &aiden_i18n::tr!("overlays_auth.enter_1_9_pick"),
					primary: true,
				},
			]
		};
		ui::col()
			.key(KEY)
			.role("omp.overlay.ask")
			.child(body)
			.child(actions_row(KEY, &buttons))
			.into()
	}

	fn key_press(&mut self, key: &Key) -> Step {
		if self.keying.is_some() {
			if key.is("escape") {
				return if self.waiting {
					Step::Finish(Effect::NotSignedIn)
				} else {
					self.back()
				};
			}
			return match self.key.key(key) {
				KeyResult::Submit => self.submit_key(),
				KeyResult::Handled | KeyResult::Ignored => Step::Stay,
			};
		}
		let count = self.entries.len();
		if key.is("escape") {
			Step::Finish(Effect::NotSignedIn)
		} else if let Some(to) = moved(key, self.selected, count) {
			self.selected = to;
			Step::Stay
		} else if let Some(i) = digit(key, count) {
			self.pick(i)
		} else if key.is("enter") {
			self.pick(self.selected)
		} else {
			Step::Stay
		}
	}

	fn action(&mut self, action: Action) -> Step {
		if self.keying.is_some() {
			return match action {
				Action::Edit(edit) => {
					self.key.edit(&edit);
					Step::Stay
				},
				Action::Undo => {
					self.key.undo();
					Step::Stay
				},
				Action::Act(act) if act == "sign-in" => self.submit_key(),
				Action::Act(act) if act == "back" => self.back(),
				_ => Step::Stay,
			};
		}
		match action {
			Action::Select(item) => {
				if let Ok(i) = item_key(&item).parse() {
					self.selected = i;
				}
				Step::Stay
			},
			Action::Activate(item) if let Ok(i) = item_key(&item).parse() => self.pick(i),
			Action::Act(act) if act == "later" => Step::Finish(Effect::NotSignedIn),
			Action::Act(act) if act == "sign-in" => self.pick(self.selected),
			_ => Step::Stay,
		}
	}

	fn feed(&mut self, feed: Feed) {
		if let Feed::Failed(err) = feed {
			self.waiting = false;
			self.error = Some(err);
		}
	}
}

/// The sign-out confirm (`logout`): Enter signs out, Esc keeps the account.
pub struct SignOut {
	/// The agent's name.
	agent: String,
	/// What signing out means here, when known.
	note:  Option<String>,
}

impl SignOut {
	/// The confirm for signing out of `agent`.
	pub fn new(agent: &str, note: Option<String>) -> Self {
		Self { agent: agent.to_owned(), note }
	}
}

impl Overlay for SignOut {
	fn key(&self) -> &str {
		SIGN_OUT
	}

	fn docked(&self) -> bool {
		true
	}

	fn node(&self, _id: &str) -> Node<Msg> {
		let button = |act: &str, label: &str, key: &str| {
			ui::row()
				.align("center")
				.gap("xs")
				.key(act)
				.role("omp.btn")
				.title(format!("{label}  {key}"))
				.on_click(msg(SIGN_OUT, Action::Act(act.to_owned())))
				.child(ui::text(label).key("label"))
				.child(ui::kbd([key]).key("keys"))
		};
		let mut body = ui::col().gap("md").key("body").child(
			ui::md(aiden_i18n::tr!("overlays_auth.sign_out_of", agent = self.agent.as_str()))
				.key("question")
				.role("omp.ask.question"),
		);
		if let Some(note) = &self.note {
			body = body.child(ui::text(note.as_str()).key("note").wrap("word"));
		}
		let actions = ui::row()
			.align("center")
			.gap("sm")
			.key("actions")
			.role("omp.actions")
			.child(ui::spacer().grow(1.0).key("fill"))
			.child(button("cancel", &aiden_i18n::tr!("overlays_auth.cancel"), "escape"))
			.child(
				button("sign-out", &aiden_i18n::tr!("overlays_auth.sign_out"), "enter").tone("error"),
			);
		ui::col()
			.key(SIGN_OUT)
			.role("omp.overlay.ask")
			.child(body)
			.child(actions)
			.into()
	}

	fn key_press(&mut self, key: &Key) -> Step {
		if key.is("enter") {
			Step::Finish(Effect::Logout)
		} else if key.is("escape") {
			Step::Close
		} else {
			Step::Stay
		}
	}

	fn action(&mut self, action: Action) -> Step {
		match action {
			Action::Act(act) if act == "sign-out" => Step::Finish(Effect::Logout),
			Action::Act(act) if act == "cancel" => Step::Close,
			_ => Step::Stay,
		}
	}
}

#[cfg(test)]
mod tests {
	use serde_json::json;
	use aiden_acp::ext;

	use super::*;

	/// The launch spec `program args…`.
	fn spec(program: &str, args: &[&str]) -> Spec {
		Spec {
			program: PathBuf::from(program),
			args:    args.iter().map(|a| (*a).to_owned()).collect(),
			env:     Vec::new(),
		}
	}

	/// Auth methods from their wire form.
	fn methods(value: Value) -> Vec<acp::AuthMethod> {
		serde_json::from_value(value).expect("valid auth methods")
	}

	/// The `(program, args)` of a terminal method.
	fn command(method: &Method) -> (String, Vec<String>) {
		match method {
			Method::Terminal { program, args, .. } => (program.display().to_string(), args.clone()),
			other => panic!("a terminal method, got {other:?}"),
		}
	}

	#[test]
	fn qwen_agent_method_with_terminal_meta_runs_the_agent() {
		let list = entries(
			&methods(json!([{
				"id": "openai", "name": "Use OpenAI API key",
				"_meta": {"type": "terminal", "args": ["--auth-type=openai"]},
			}])),
			Some(&spec("/usr/local/bin/qwen", &["--acp"])),
		);
		assert_eq!(
			command(&list[0].method),
			("/usr/local/bin/qwen".into(), vec!["--acp".into(), "--auth-type=openai".into()])
		);
	}

	#[test]
	fn vibe_absolute_args_are_the_whole_command() {
		let list = entries(
			&methods(json!([
				{"id": "browser-auth", "name": "Sign in"},
				{"id": "vibe-setup", "name": "Set up", "type": "terminal",
					"args": ["/opt/vibe/bin/vibe-acp", "--setup"],
					"_meta": {"terminal-auth": {"command": "vibe-acp", "args": ["--setup"]}}},
			])),
			Some(&spec("/opt/vibe/bin/vibe-acp", &[])),
		);
		assert_eq!(list[0].method, Method::Agent(acp::AuthMethodId::new("browser-auth")));
		assert_eq!(
			command(&list[1].method),
			("/opt/vibe/bin/vibe-acp".into(), vec!["--setup".into()])
		);
	}

	#[test]
	fn junie_override_args_replace_the_spec_flag() {
		let list = entries(
			&methods(json!([{
				"id": "junie-cli", "name": "Junie CLI", "type": "terminal",
				"args": ["--acp=false"], "env": {"JUNIE_HOME": "/tmp/junie"},
			}])),
			Some(&spec("/usr/local/bin/junie", &["--acp=true"])),
		);
		match &list[0].method {
			Method::Terminal { program, args, env } => {
				assert_eq!(program, Path::new("/usr/local/bin/junie"));
				assert_eq!(args, &["--acp=false"]);
				assert!(env.contains(&("JUNIE_HOME".into(), "/tmp/junie".into())));
			},
			other => panic!("a terminal method, got {other:?}"),
		}
	}

	#[test]
	fn args_naming_the_program_are_the_whole_command() {
		let list = entries(
			&methods(
				json!([{"id": "t", "name": "Login", "type": "terminal", "args": ["agent", "login"]}]),
			),
			Some(&spec("/usr/bin/agent", &["acp"])),
		);
		assert_eq!(command(&list[0].method), ("/usr/bin/agent".into(), vec!["login".into()]));
	}

	#[test]
	fn kimi_legacy_meta_and_error_methods_are_one_entry() {
		let mut all = methods(json!([{
			"id": "login", "name": "Login",
			"_meta": {"terminal-auth": {"command": "/Users/me/.local/bin/kimi", "args": ["login"], "env": {}, "type": "terminal"}},
		}]));
		all.extend(ext::error_auth_methods(Some(&json!({
			"authMethods": [{"id": "login", "name": "Login", "type": "terminal", "args": ["login"]}],
		}))));
		let list = entries(&all, Some(&spec("/Users/me/.local/bin/kimi", &["acp"])));
		assert_eq!(list.len(), 1);
		assert_eq!(
			command(&list[0].method),
			("/Users/me/.local/bin/kimi".into(), vec!["login".into()])
		);
	}

	/// Gemini 0.60's methods.
	fn gemini() -> Vec<Entry> {
		entries(
			&methods(json!([
				{"id": "oauth-personal", "name": "Log in with Google"},
				{"id": "gemini-api-key", "name": "Use Gemini API key", "description": "Requires GEMINI_API_KEY",
					"_meta": {"api-key": {"provider": "google"}}},
				{"id": "vertex-ai", "name": "Vertex AI"},
			])),
			None,
		)
	}

	#[test]
	fn gemini_api_key_method_asks_for_a_key() {
		let list = gemini();
		match &list[1].method {
			Method::ApiKey { id, prompt, key } => {
				assert_eq!(&*id.0, "gemini-api-key");
				assert_eq!(prompt.provider.as_deref(), Some("google"));
				assert!(key.is_empty());
			},
			other => panic!("an API-key method, got {other:?}"),
		}
		assert_eq!(list[0].method, Method::Agent(acp::AuthMethodId::new("oauth-personal")));
	}

	#[test]
	fn the_key_is_typed_masked_and_sent_with_the_method() {
		let mut auth = Auth::new("Gemini", gemini()).reason("Missing API key");
		assert!(matches!(auth.key_press(&Key::named("2")), Step::Stay));
		assert_eq!(auth.keying, Some(1));
		assert!(matches!(auth.key_press(&Key::named("enter")), Step::Stay), "no key yet");
		for c in "AIza-secret".chars() {
			let c = c.to_string();
			auth.key_press(&Key { name: c.clone(), text: Some(c), ..Key::default() });
		}
		let node = format!("{:?}", auth.node("dock.composer.dialog.auth"));
		assert!(!node.contains("AIza-secret"));
		assert!(node.contains("Missing API key"));
		match auth.key_press(&Key::named("enter")) {
			Step::Run(Effect::Authenticate(method)) => {
				assert!(!format!("{method:?}").contains("AIza-secret"), "Debug redacts the key");
				match method {
					Method::ApiKey { key, .. } => assert_eq!(key, "AIza-secret"),
					other => panic!("an API-key method, got {other:?}"),
				}
			},
			_ => panic!("Enter signs in with the key"),
		}
		auth.feed(Feed::Failed("Invalid key".into()));
		assert!(!auth.waiting);
		assert!(
			matches!(auth.key_press(&Key::named("escape")), Step::Stay),
			"Esc goes back to the list"
		);
		assert_eq!(auth.keying, None);
	}

	#[test]
	fn configure_lists_a_terminal_entry_first() {
		let goose =
			entries(&methods(json!([{"id": "goose-provider", "name": "Configure provider"}])), None);
		let mut auth = Auth::new("Goose", goose)
			.reason("Failed to resolve provider")
			.configure("Run goose configure", vec!["goose".into(), "configure".into()]);
		match auth.key_press(&Key::named("enter")) {
			Step::Finish(Effect::Authenticate(method)) => {
				assert_eq!(command(&method), ("goose".into(), vec!["configure".into()]));
			},
			_ => panic!("Enter runs goose configure"),
		}
	}
}
