//! The exchange as a TSP flow surface: output among the shell's rows, in the
//! UI face, that stays in the scrollback once the exchange is over.
//!
//! While omp works, a glass card pops up under the question: the Aiden
//! mark turning in a glow of its colors, then the last [`TAIL`] characters
//! of what omp thinks (in dim italics), says or means to look up, cut at
//! the start, the card growing as they stream in (its verb shimmers there
//! until something streams). Once omp hands the turn back, the card makes
//! way for what it said, gliding into a proposal's.
//!
//! Everything is set on one grid, at most a readable measure wide: a glyph
//! column (omp's starburst on what it says; `?` on its questions; an arrow
//! on the user's answers) and a text column, so alignment and indentation
//! do the grouping a border would. A proposal is the one other card: the
//! mark at rest, the command in mono (the only mono there is, in plain ink:
//! it reads like the prompt line it will become) and, at its end, Esc's and
//! Enter's icon buttons (a backspace in red, a return arrow in green); what
//! it does is said dim under the card and, once the user types, the change
//! typed (`›` and the field, in the interface face, no well), which the two
//! buttons then clear and send. A verdict takes the glass, the buttons and
//! the sentence away, leaving the command where it was, a glyph saying
//! which in the mark's place (a revised or dismissed one faded). omp's
//! question carries a composer: its field with Esc's quiet button and the
//! filled one doing what Enter does (Answer); a bare `?` gets one alone
//! (Ask). The model's name is the mark's tooltip. All of it sits right
//! under the transcript, not at the pane's foot: the exchange is the prompt
//! line's output.
//!
//! The look ships with Aiden, not here: its `ask.css` role sheet
//! (`aiden_surface::SHEETS`) styles each node by its `role`.

use std::borrow::Cow;

use aiden_sdk::ui::{self, Node, Span, View};

use crate::{
	field::Field,
	transcript::{Ask, Doing, Entry, Live, Phase, Proposal, Step, Verdict},
};

/// The characters of what omp says that the live card shows, the latest
/// last.
const TAIL: usize = 140;

/// The widest the exchange gets, in cells: a readable measure, keeping the
/// composer's buttons near what they answer.
const MEASURE: f64 = 96.0;

/// omp's mark on its replies: the starburst.
const MARK: &str = "✻";

/// The `motionKey` of the card that pops up for the turn: the live one,
/// then the open proposal it turns into.
const CARD: &str = "card";

/// What the view's handlers report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
	/// Enter's button: what Enter does.
	Submit,
	/// Esc's button: what Esc does (clear, dismiss, cancel).
	Escape,
	/// A click asked for the keys.
	Focus,
}

/// The view of `ask`, ending in the live card while omp works and in the
/// composer (around `field`) while the exchange waits for the user.
pub fn view(ask: &Ask, field: &Field) -> View<Msg> {
	View::new().main(vec![column(ask, field).into()])
}

/// `main`'s one column, `ask`: the cards glide in it as they change.
fn column(ask: &Ask, field: &Field) -> ui::Col<Msg> {
	let column = ui::col()
		.key("ask")
		.gap("sm")
		.max(ui::Bound::w(ui::Extent::Ch(MEASURE)))
		.transition("layout")
		.children(
			ask.entries
				.iter()
				.enumerate()
				.map(|(at, entry)| self::entry(ask, at, entry, field)),
		);
	match &ask.phase {
		Phase::Prompting => column.child(composer(
			field,
			"? ",
			aiden_i18n::tr!("view.prompt"),
			aiden_i18n::tr!("view.send_ask"),
		)),
		Phase::Working => column.child(live(ask)),
		Phase::Answering { .. } | Phase::Deciding { .. } | Phase::Over(_) => column,
	}
}

/// The field's id while it shows, as [`view`] nests it: in the composer of
/// the open question (the last entry) or of the question itself, or under
/// the open proposal at `at` once a change is typed there.
pub fn field_id(ask: &Ask, field: &Field) -> Option<String> {
	match ask.phase {
		Phase::Prompting => Some(String::from("main.ask.composer.field")),
		Phase::Answering { .. } => {
			Some(format!("main.ask.{}.body.composer.field", ask.entries.len().checked_sub(1)?))
		},
		Phase::Deciding { at, .. } if !field.text.is_empty() => Some(format!("main.ask.{at}.change")),
		Phase::Deciding { .. } | Phase::Working | Phase::Over(_) => None,
	}
}

/// Entry `at`, holding the composer when it is what the user answers now.
fn entry(ask: &Ask, at: usize, entry: &Entry, field: &Field) -> Node<Msg> {
	match entry {
		Entry::Prompt(question) => {
			ui::text(vec![Span::new("? ").style("accent strong"), Span::new(question).style("strong")])
				.key(at)
				.into()
		},
		Entry::Asked(question) => {
			let question = ui::md(question).key("text").role("ask.asked");
			if matches!(ask.phase, Phase::Answering { .. }) && at + 1 == ask.entries.len() {
				let composer = composer(
					field,
					"› ",
					aiden_i18n::tr!("view.answer"),
					aiden_i18n::tr!("view.send_answer"),
				);
				let body = ui::col().gap("xs").child(question).child(composer);
				said(glyph("help", "accent"), body.into()).key(at).into()
			} else {
				said(glyph("help", "muted"), question.into()).key(at).into()
			}
		},
		Entry::Answer(answer) => {
			said(glyph("corner-down-right", "muted"), ui::text(answer.as_str()).into())
				.key(at)
				.into()
		},
		Entry::Change(change) => said(glyph("pen", "muted"), ui::text(change.as_str()).into())
			.key(at)
			.into(),
		Entry::Proposal(proposal) => {
			let open = matches!(ask.phase, Phase::Deciding { at: deciding, .. } if deciding == at);
			self::proposal(ask, proposal, open.then_some(field))
				.key(at)
				.into()
		},
		Entry::Reply(reply) => said(mark(ask), ui::md(reply).role("ask.reply").into())
			.key(at)
			.into(),
		Entry::Failed(why) => {
			said(glyph("x-circle", "error"), ui::text(Span::new(why).style("error")).into())
				.key(at)
				.into()
		},
		Entry::Stopped => {
			let stopped = ui::text(Span::new(aiden_i18n::tr!("view.stopped")).style("muted"));
			said(glyph("x-circle", "muted"), stopped.into())
				.key(at)
				.into()
		},
	}
}

/// While omp works: the card saying what it does, the mark turning.
fn live(ask: &Ask) -> ui::Row<Msg> {
	let status = status(&ask.live);
	let said = tail(status.said);
	let said: Node<Msg> = if said.is_empty() {
		ui::shimmer(status.verb.into_owned()).into()
	} else {
		ui::text(said)
			.role(if status.thought {
				"ask.thought"
			} else {
				"ask.text"
			})
			.wrap("none")
			.truncate("start")
			.into()
	};
	ui::row()
		.key("live")
		.motion_key(CARD)
		.role("ask.card")
		.align("center")
		.child(logo(ask, "ask.logo"))
		.child(said.key("said").shrink(1.0))
}

/// What the live card says omp does.
#[derive(Debug)]
pub struct Status<'a> {
	/// What it does: "Thinking", "Reading" …
	pub verb:    Cow<'static, str>,
	/// What the tool running reads or searches.
	pub target:  Option<&'a str>,
	/// What it says meanwhile: its reasoning, the running tool's reason or
	/// the text it writes.
	pub said:    &'a str,
	/// `said` is reasoning (or a tool's reason), not text it writes.
	pub thought: bool,
}

/// What the live card says of `live`.
pub fn status(live: &Live) -> Status<'_> {
	let thought = |verb| Status { verb, target: None, said: live.thought.as_str(), thought: true };
	match live.doing() {
		Doing::Step(step) => {
			let said = if step.intent.trim().is_empty() {
				live.thought.as_str()
			} else {
				step.intent.as_str()
			};
			let target = Some(step.target.as_str()).filter(|target| !target.is_empty());
			Status { verb: verb(step), target, said, thought: true }
		},
		Doing::Thinking => thought(aiden_i18n::tr!("view.thinking")),
		Doing::Writing => Status {
			verb:    aiden_i18n::tr!("view.writing"),
			target:  None,
			said:    live.text.as_str(),
			thought: false,
		},
		Doing::Waiting => thought(aiden_i18n::tr!("view.working")),
	}
}

/// What the live card says omp does while `step` runs.
fn verb(step: &Step) -> Cow<'static, str> {
	match step.name.as_str() {
		"read" => aiden_i18n::tr!("view.reading"),
		"grep" => aiden_i18n::tr!("view.searching"),
		"glob" => aiden_i18n::tr!("view.finding"),
		crate::docs::NAME => aiden_i18n::tr!("view.reading_docs"),
		_ => aiden_i18n::tr!("view.looking"),
	}
}

/// `text`'s end as one line: at most its last [`TAIL`] characters,
/// whitespace runs as one space, Markdown's `*` and `` ` `` gone, "…"
/// before it when it was cut.
pub fn tail(text: &str) -> String {
	let start = text
		.char_indices()
		.rev()
		.nth(TAIL - 1)
		.map_or(0, |(at, _)| at);
	let mut line = String::with_capacity(text.len() - start + '…'.len_utf8());
	if start > 0 {
		line.push('…');
	}
	let cut = line.len();
	let mut space = false;
	for c in text[start..].chars() {
		if c.is_whitespace() {
			space = line.len() > cut;
		} else if c != '*' && c != '`' {
			if space {
				line.push(' ');
				space = false;
			}
			line.push(c);
		}
	}
	line
}

/// A proposal: its card, holding the command and, while it is open
/// (`field` given), Esc's and Enter's buttons, then what it does under it
/// and the change typed into `field`, if any. Decided, the card loses its
/// glass and buttons, a glyph saying the verdict in the mark's place.
fn proposal(ask: &Ask, proposal: &Proposal, field: Option<&Field>) -> ui::Col<Msg> {
	let past = matches!(proposal.state, Verdict::Revised | Verdict::Dismissed);
	let command = ui::code(proposal.command.as_str())
		.key("command")
		.role(if past {
			"ask.command.past"
		} else {
			"ask.command"
		})
		.wrap(true)
		.grow(1.0)
		.shrink(1.0);
	let card = ui::row().key("card").align("center");
	let Some(field) = field else {
		let sign = match proposal.state {
			Verdict::Open | Verdict::Used => {
				verdict("check", "success", aiden_i18n::tr!("view.used"))
			},
			Verdict::Revised => verdict("pen", "muted", aiden_i18n::tr!("view.revised")),
			Verdict::Dismissed => verdict("x", "muted", aiden_i18n::tr!("view.dismissed")),
		};
		let card = card.role("ask.card.past").child(sign).child(command);
		return ui::col().child(card);
	};
	let typed = !field.text.is_empty();
	let (drop, take) = if typed {
		(aiden_i18n::tr!("view.clear"), aiden_i18n::tr!("view.revise"))
	} else {
		(aiden_i18n::tr!("view.dismiss"), aiden_i18n::tr!("view.use"))
	};
	let card = card
		.motion_key(CARD)
		.role("ask.card.open")
		.child(logo(ask, "ask.logo.still"))
		.child(command)
		.child(act("drop", "backspace", drop, Msg::Escape))
		.child(act("take", "corner-down-left", take, Msg::Submit));
	let mut body = ui::col()
		.gap("xs")
		.child(card)
		.child(ui::text(proposal.why.as_str()).key("why").role("ask.why"));
	if typed {
		body = body.child(input(field, "› ").key("change").role("ask.field.change"));
	}
	body
}

/// A line someone said: its `sign` in the glyph column, `body` in the text
/// column.
fn said(sign: Node<Msg>, body: Node<Msg>) -> ui::Row<Msg> {
	ui::row()
		.gap("sm")
		.align("start")
		.child(sign.key("icon"))
		.child(body.key("body").grow(1.0).shrink(1.0))
}

/// The glyph `icon` in `tone`.
fn glyph(icon: &str, tone: &str) -> Node<Msg> {
	ui::icon(icon).role("ask.mark").tone(tone).into()
}

/// A decided proposal's glyph: `icon` in `tone`, the verdict on hover.
fn verdict(icon: &str, tone: &str, verdict: Cow<'static, str>) -> Node<Msg> {
	ui::icon(icon)
		.key("icon")
		.role("ask.mark")
		.tone(tone)
		.title(verdict.into_owned())
		.into()
}

/// The model's name, once omp named it.
fn model(ask: &Ask) -> Option<&str> {
	let model = ask.model.as_deref()?;
	Some(model.rsplit('/').next().unwrap_or(model))
}

/// omp's mark on what it says ([`MARK`]), the model's name on hover.
fn mark(ask: &Ask) -> Node<Msg> {
	let mark = ui::text(MARK).role("ask.mark");
	match model(ask) {
		Some(model) => mark.title(model).into(),
		None => mark.into(),
	}
}

/// The Aiden mark on a card, in `role` (`ask.logo` turns and glows,
/// `ask.logo.still` rests), the model's name on hover.
fn logo(ask: &Ask, role: &str) -> Node<Msg> {
	let logo = ui::spinner().key("logo").role(role).style("mark");
	match model(ask) {
		Some(model) => logo.title(model).into(),
		None => logo.into(),
	}
}

/// The quiet button doing what Esc does, named `what`.
fn escape(what: Cow<'static, str>) -> ui::Button<Msg> {
	ui::button(what.into_owned())
		.key("esc")
		.variant("quiet")
		.size("sm")
		.keys(["escape"])
		.on_click(Msg::Escape)
}

/// An icon-only quiet button at a card's end, `key` (the sheet colors it as
/// `ask.act.<key>`): `icon`, `title` on hover, sending `msg`.
fn act(key: &str, icon: &str, title: Cow<'static, str>, msg: Msg) -> ui::Button<Msg> {
	ui::button("")
		.key(key)
		.role(format!("ask.act.{key}"))
		.icon(icon)
		.variant("quiet")
		.size("sm")
		.title(title.into_owned())
		.on_click(msg)
}

/// `field` as a prompt line: `sign` in the accent, then its text and caret.
fn input(field: &Field, sign: &'static str) -> ui::Input<Msg> {
	ui::input()
		.role("ask.field")
		.prompt(Span::new(sign).style("accent strong"))
		.text(field.text.as_str())
		.cursor(field.cursor())
		.on_focus(Msg::Focus)
		.grow(1.0)
		.shrink(1.0)
}

/// A composer: `field` after `sign` (`placeholder` while empty), Esc's
/// quiet button, and the filled one, named `action`, doing what Enter does
/// once something is typed.
fn composer(
	field: &Field,
	sign: &'static str,
	placeholder: Cow<'static, str>,
	action: Cow<'static, str>,
) -> ui::Row<Msg> {
	let typed = !field.text.is_empty();
	let esc = if typed {
		aiden_i18n::tr!("view.clear")
	} else {
		aiden_i18n::tr!("view.cancel")
	};
	ui::row()
		.key("composer")
		.gap("sm")
		.align("center")
		.child(
			input(field, sign)
				.key("field")
				.placeholder(placeholder.into_owned()),
		)
		.child(escape(esc))
		.child(
			ui::button(action)
				.key("go")
				.variant("primary")
				.size("sm")
				.keys(["enter"])
				.disabled(!typed)
				.on_click(Msg::Submit),
		)
}

#[cfg(test)]
mod tests {
	use serde_json::{Value, json};

	use super::*;

	/// The node `id` names in `ask`'s view with `field` (`main.` and then
	/// keys), if any.
	fn node(ask: &Ask, field: &Field, id: &str) -> Option<Value> {
		let root = Node::from(column(ask, field)).to_json();
		let mut path = id.strip_prefix("main.")?.split('.');
		let key = |node: &Value| match &node["p"]["key"] {
			Value::String(key) => key.clone(),
			other => other.to_string(),
		};
		(key(&root) == path.next()?).then_some(())?;
		path.try_fold(root, |node, step| {
			node["c"]
				.as_array()?
				.iter()
				.find(|child| key(child) == step)
				.cloned()
		})
	}

	#[test]
	fn the_field_id_names_the_input_wherever_the_field_shows() {
		let drive = |args: Value| json!({"type": "host_tool_call", "id": "c", "toolName": "drive", "arguments": args});
		let mut ask = Ask::new();
		let empty = Field::default();
		let mut typed = Field::default();
		typed.text = String::from("only hidden");
		let mut seen = Vec::new();
		let mut check = |ask: &Ask, field: &Field| {
			let id = field_id(ask, field).expect("the field shows");
			let input = node(ask, field, &id).unwrap_or_else(|| panic!("no node {id}"));
			assert_eq!(input["k"], "input", "{id}");
			seen.push(id);
		};
		check(&ask, &empty);
		ask.submit("why?");
		assert_eq!(field_id(&ask, &typed), None, "omp works");
		ask.frame(&drive(json!({"action": "ask", "text": "Which one?"})));
		check(&ask, &empty);
		ask.submit("the first");
		ask.frame(&drive(json!({"action": "propose", "text": "Lists it", "command": "ls"})));
		assert_eq!(field_id(&ask, &empty), None, "a proposal shows no field until typed into");
		check(&ask, &typed);
		assert_eq!(seen.len(), 3);
	}

	#[test]
	fn tail_is_one_line_cut_at_a_char_boundary() {
		assert_eq!(
			tail("  **Plan**\n\nread `Cargo.toml`,\tthen  grep "),
			"Plan read Cargo.toml, then grep"
		);
		let long = format!("{}ü end", "é".repeat(TAIL));
		let cut = tail(&long);
		assert!(cut.starts_with('…') && cut.ends_with("ü end"), "{cut}");
		assert_eq!(cut.chars().count(), TAIL + 1);
	}
}
