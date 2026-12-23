//! What every Studio page shares: how it names people, places and counts, the
//! dot that says how a row stands, the lines that stay closed until someone
//! wants them, and the work told for the reader's role.
//!
//! The grammar (`styles/aiden-studio.css`): a page is one column on the
//! window's raised panel. Its title is what waits for the reader, else how
//! things stand, and its size makes it first, not a box. Space groups the
//! rest. A dot's shape is a row's state; gold is the one thing that waits for
//! the reader, red what conflicts or stops.

use aiden_aidlcx_view::{QuestionEntry, RoleLens};
use aiden_studio_icons::Icon;
use aiden_ui::{Document, NodeId, ui};

use super::StudioAction;

/// The address projected events know this window's operator by.
pub(super) const OPERATOR: &str = "operator@rbc.com";

const LENSES: [RoleLens; 3] = [RoleLens::Business, RoleLens::Architecture, RoleLens::Engineering];

/// How a row stands, told by its dot's shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Dot {
	Done,
	/// Not started, or free to take.
	Open,
	/// In someone's hands.
	Live,
	/// Waits for the reader.
	You,
	/// Failed, blocked or in conflict.
	Stop,
}

impl Dot {
	pub(super) const fn class(self) -> &'static str {
		match self {
			Self::Done => "pg-dot done",
			Self::Open => "pg-dot",
			Self::Live => "pg-dot live",
			Self::You => "pg-dot you",
			Self::Stop => "pg-dot stop",
		}
	}

	/// Its name for a screen reader.
	pub(super) const fn label(self) -> &'static str {
		match self {
			Self::Done => "Done",
			Self::Open => "Not started",
			Self::Live => "In progress",
			Self::You => "Needs you",
			Self::Stop => "Stopped",
		}
	}
}

/// A line that opens in place on what only some readers want.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Fold {
	Questions,
	Pins,
	About,
	Floor,
	Path,
	Terms,
	Evidence,
	Digest,
	Checks,
	Held,
	Sums,
	Policy,
	/// How the page's result came about.
	Coach,
}

/// A person by the name before their address's `@`; the operator is "you".
pub(super) fn person(address: &str) -> &str {
	if address == OPERATOR {
		"you"
	} else {
		address.split('@').next().unwrap_or(address)
	}
}

/// A legal entity by its city; a code the studio does not know stands as is.
pub(super) fn place(entity: &str) -> &str {
	match entity {
		"CA-TOR" => "Toronto",
		"UK-LDN" => "London",
		"EU-FRA" => "Frankfurt",
		"US-NYC" => "New York",
		"ZERO-DATA-BLUEPRINT" => "Blueprint",
		other => other,
	}
}

/// `1 gate`, `3 gates`.
pub(super) fn count(n: usize, one: &str, many: &str) -> String {
	format!("{n} {}", if n == 1 { one } else { many })
}

/// `U2`, `U2 and U3`, `U1, U2 and U3`.
pub(super) fn list(items: &[&str]) -> String {
	match items {
		[] => String::new(),
		[one] => (*one).to_owned(),
		[rest @ .., last] => format!("{} and {last}", rest.join(", ")),
	}
}

/// The parts that say something, a comma between them; a leading "you" starts
/// the line.
pub(super) fn join(parts: &[&str]) -> String {
	let mut text = parts
		.iter()
		.copied()
		.filter(|p| !p.is_empty())
		.collect::<Vec<_>>()
		.join(", ");
	if text.starts_with("you") {
		text.replace_range(..1, "Y");
	}
	text
}

/// Text whose IDs (TS-1, EU-FRA) never break at a hyphen.
pub(super) fn whole(text: &str) -> String {
	text.replace('-', "\u{2011}")
}

/// A wire word as text: `in_review` reads "In review".
pub(super) fn sentence(wire: &str) -> String {
	let mut words = wire.replace(['_', '-'], " ");
	if let Some(first) = words.get_mut(..1) {
		first.make_ascii_uppercase();
	}
	words
}

/// A choice's words and what its file notes after them: "… (Recommended)".
pub(super) fn noted(choice: &str) -> (&str, &str) {
	choice
		.split_once(" (")
		.map_or((choice, ""), |(words, note)| (words, note.trim_end_matches(')')))
}

/// A choice as a label, its note after a comma.
pub(super) fn worded(choice: &str) -> String {
	let (words, note) = noted(choice);
	if note.is_empty() {
		words.to_owned()
	} else {
		format!("{words}, {}", note.to_lowercase())
	}
}

/// `aria-expanded`, `aria-pressed` and their kin.
pub(super) const fn flag(on: bool) -> &'static str {
	if on { "true" } else { "false" }
}

/// The line that opens and closes `id`. It is one node under `parent`, so each
/// takes a parent of its own.
pub(super) fn fold(
	doc: &mut Document,
	parent: NodeId,
	id: Fold,
	open: bool,
	label: &str,
) -> NodeId {
	ui!(retain doc, parent =>
		<button class="pg-more" type="button" aria-expanded={flag(open)} on:click={StudioAction::Fold(id)}>
			<i:chev-r/><span>{label}</span>
		</button>
	)
}

/// Names and values, one pair a line.
pub(super) fn facts(
	doc: &mut Document,
	parent: NodeId,
	facts: &[(&'static str, String)],
) -> NodeId {
	ui!(retain doc, parent =>
		<dl class="pg-facts">
			for (name, value) in facts, key = *name {
				<div><dt>{*name}</dt><dd>{value.as_str()}</dd></div>
			}
		</dl>
	)
}

/// How a result came about, one step after another.
pub(super) fn steps(
	doc: &mut Document,
	parent: NodeId,
	steps: &[(&'static str, String)],
) -> NodeId {
	ui!(retain doc, parent =>
		<div class="pg-body">
			for (title, text) in steps, key = *title {
				<div class="pg-item">
					<p class="pg-h2">{*title}</p>
					<p class="pg-copy">{whole(text)}</p>
				</div>
			}
		</div>
	)
}

/// The work told for the reader's role, the roles to read it as, and its
/// facts.
pub(super) fn about(
	doc: &mut Document,
	parent: NodeId,
	current: RoleLens,
	copy: &str,
	about: &[(&'static str, String)],
) -> NodeId {
	let copy = whole(copy);
	ui!(retain doc, parent =>
		<div class="pg-body">
			<div class="pg-roles" role="group" aria-label="Written for">
				for lens in LENSES, key = lens.label() {
					<button class="btn quiet sm" class:on={lens == current} type="button" aria-pressed={flag(lens == current)}
						on:click={StudioAction::SetLens(lens)}>{lens.label()}</button>
				}
			</div>
			<p class="pg-copy">{copy}</p>
			{|doc, parent| facts(doc, parent, about)}
		</div>
	)
}

/// A question's choices as buttons: the one its file recommends leads, the one
/// already given wears a check.
pub(super) fn choices(doc: &mut Document, parent: NodeId, q: &QuestionEntry) -> NodeId {
	ui!(retain doc, parent =>
		<div class="pg-acts" role="group" aria-label={q.prompt.as_str()}>
			for choice in &q.choices, key = choice.clone() {
				<button class="btn" class:accent={q.answer.is_none() && noted(choice).1.eq_ignore_ascii_case("recommended")} type="button"
					on:click={StudioAction::AnswerQuestion {
						question_id: q.id.clone(),
						answer:      choice.clone(),
					}}>
					if q.answer.as_deref() == Some(choice.as_str()) { <i:check/> }
					<span>{worded(choice)}</span>
				</button>
			}
		</div>
	)
}

/// Questions with their answers. An answered one can show its choices again.
pub(super) fn questions(
	doc: &mut Document,
	parent: NodeId,
	questions: &[&QuestionEntry],
	reopened: Option<&str>,
) -> NodeId {
	ui!(retain doc, parent =>
		<div class="pg-body">
			for q in questions, key = q.id.clone() {
				<div class="pg-item">
					<div class="pg-row">
						<span class="pg-t">{q.prompt.as_str()}</span>
						if q.answer.is_some() {
							<button class="btn sm" type="button" aria-expanded={flag(reopened == Some(q.id.as_str()))}
								on:click={StudioAction::OpenQuestion(q.id.clone())}>"Change"</button>
						}
					</div>
					if let Some(answer) = &q.answer {
						<p class="pg-under">{answered(answer, q.answered_by.as_deref())}</p>
					}
					if q.answer.is_none() || reopened == Some(q.id.as_str()) {
						{|doc, parent| choices(doc, parent, q)}
					}
				</div>
			}
		</div>
	)
}

fn answered(answer: &str, by: Option<&str>) -> String {
	let words = worded(answer);
	match by {
		Some(by) => format!("{words}. Answered by {}.", person(by)),
		None => words,
	}
}
