//! What an ID stands for: a legal entity's LEI, a piece of work
//! (`YYMMDD-<slug>`) or a Jira key (`RBC-<digits>`).
//!
//! It is looked up in what this window already holds, so nothing is sent. The
//! answer is a card in the panel's corner (`#ad-glimpse`): it shows while the
//! pointer rests on the ID in a terminal with ⌘ held (`view/termlinks.rs`), and
//! a ⌘-click keeps it open to hand the ID to the agent.

use std::ops::Range;

use aiden_aidlcx_view::{CanonicalAidlcxSnapshot, QuotedArtifact, QuotedSourceKind};
use aiden_ontology::{CounterpartyResolver, validate_lei};
use aiden_ui::{Modifiers, ui};

use super::{StudioAction, StudioSurface, card_of, page, present, team};
use crate::view::{Aiden, keymap, peek, prefs};

/// What kind of ID it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstTokenKind {
	/// A legal entity's 20-character LEI (ISO 17442).
	CounterpartyLei,
	/// A piece of the squad's work (`YYMMDD-<slug>`).
	AidlcxIntent,
	/// An RBC Jira key (`RBC-<digits>`).
	RbcJiraKey,
}

impl InstTokenKind {
	/// Its name in `aiden ctl state`.
	#[must_use]
	pub const fn badge(self) -> &'static str {
		match self {
			Self::CounterpartyLei => "COUNTERPARTY LEI",
			Self::AidlcxIntent => "AIDLCx INTENT",
			Self::RbcJiraKey => "RBC JIRA · SPEC LOCK",
		}
	}

	/// Its name on the card.
	const fn name(self) -> &'static str {
		match self {
			Self::CounterpartyLei => "Legal entity",
			Self::AidlcxIntent => "Intent",
			Self::RbcJiraKey => "Jira key",
		}
	}
}

/// What the card says about one ID.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstGlimpse {
	/// What kind of ID it is.
	pub kind:        InstTokenKind,
	/// The ID as its source writes it.
	pub token:       String,
	/// What it stands for.
	pub title:       String,
	/// The line under the title.
	pub subtitle:    String,
	/// Whether that line tells of a conflict.
	pub conflict:    bool,
	/// A sentence or two, where there is more to say.
	pub detail:      String,
	/// Names and values.
	pub fields:      Vec<(&'static str, String)>,
	/// The legal entity it counts under.
	pub entity_tag:  String,
	/// What "Pin to Run" hands the agent.
	pub pin_payload: QuotedArtifact,
}

/// A card on an ID.
pub(super) struct Card {
	/// What it says.
	pub(super) says: InstGlimpse,
	/// The place it was opened on, the only one it shows on.
	pub(super) on:   StudioSurface,
	/// It stands at the panel's foot: its usual corner is under the pointer.
	pub(super) low:  bool,
}

/// The word at `idx` of a terminal row's `chars`, where it is long enough to be
/// an ID.
#[must_use]
pub fn word_at(chars: &[char], idx: usize) -> Option<Range<usize>> {
	let part = |c: &char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
	if !chars.get(idx).is_some_and(part) {
		return None;
	}
	let before = chars[..idx].iter().rposition(|c| !part(c));
	let after = chars[idx..].iter().position(|c| !part(c));
	let word = before.map_or(0, |i| i + 1)..after.map_or(chars.len(), |i| idx + i);
	(word.len() >= 5).then_some(word)
}

/// What `raw` stands for, if it is an ID this window knows.
#[must_use]
pub fn resolve_token(
	raw: &str,
	snapshot: &CanonicalAidlcxSnapshot,
	active_entity: &str,
) -> Option<InstGlimpse> {
	let trimmed = raw
		.trim()
		.trim_matches(|c: char| matches!(c, ',' | '.' | ';' | ':' | '(' | ')' | '[' | ']' | '"' | '\''));
	if trimmed.is_empty() {
		return None;
	}
	legal_entity(trimmed)
		.or_else(|| intent(trimmed, snapshot, active_entity))
		.or_else(|| jira_key(trimmed, snapshot, active_entity))
}

fn legal_entity(text: &str) -> Option<InstGlimpse> {
	let lei = validate_lei(text)?;
	let mut resolver = CounterpartyResolver::rbc_pilot_directory();
	let res = resolver.resolve_trade_counterparty(Some(&lei), None, None, "terminal-hover");
	if !res.matched {
		return None;
	}
	let group_id = res
		.firm_group_id
		.clone()
		.unwrap_or_else(|| String::from("UNGROUPED"));
	let group = resolver
		.group(&group_id)
		.map_or_else(|| group_id.clone(), |g| g.canonical_name.clone());
	// A child fund can be known by its parent alone.
	let record = res.legal_entity.as_ref();
	let title = record.map_or_else(|| group.clone(), |le| le.legal_name.clone());
	let country = record.and_then(|le| le.domicile_country.as_deref());
	let entity_tag = String::from(match country {
		Some("GB") => "UK-LDN",
		Some("DE" | "FR" | "EU") => "EU-FRA",
		Some("US") => "US-NYC",
		_ => "CA-TOR",
	});
	let subtitle = match (record, country) {
		(Some(_), Some(_)) => page::join(&[&group, page::place(&entity_tag)]),
		(Some(_), None) => group,
		(None, _) => String::from("Only its parent is on file"),
	};
	let mut fields = vec![("LEI", lei.clone())];
	if let Some(le) = record {
		fields.extend(le.entity_form.clone().map(|form| ("Form", form)));
		fields.extend(
			le.domicile_country
				.clone()
				.map(|country| ("Country", country)),
		);
		let parent = le.direct_parent_lei.clone();
		fields.push(("Parent", parent.unwrap_or_else(|| String::from("None, it heads the group"))));
	}
	Some(InstGlimpse {
		kind: InstTokenKind::CounterpartyLei,
		token: lei.clone(),
		subtitle,
		conflict: false,
		detail: String::new(),
		fields,
		entity_tag: entity_tag.clone(),
		pin_payload: QuotedArtifact {
			kind: QuotedSourceKind::DbRow,
			reference: format!("pg17:trade_recon.legal_entity#{lei}"),
			line_start: None,
			line_end: None,
			label: format!("Counterparty LEI, {lei}"),
			excerpt: format!("{title} · {group_id} · method={:?}", res.method),
			entity_tag,
		},
		title,
	})
}

fn intent(
	text: &str,
	snapshot: &CanonicalAidlcxSnapshot,
	active_entity: &str,
) -> Option<InstGlimpse> {
	let card = snapshot
		.team_workspace
		.intents
		.iter()
		.find(|c| c.intent_id.eq_ignore_ascii_case(text))?;
	let id = &card.intent_id;
	let purpose = card.role_copy.business.as_str();
	let (subtitle, conflict) = team::standing(card);
	Some(InstGlimpse {
		kind: InstTokenKind::AidlcxIntent,
		token: id.clone(),
		title: card.title.clone(),
		subtitle,
		conflict,
		detail: purpose.to_owned(),
		fields: vec![
			("ID", id.clone()),
			("Scope", page::sentence(card.scope.as_str())),
			("Phase", format!("{}, stage {}", card.phase.label(), card.stage)),
			("Contract", card.contract_digest_short.clone()),
			("Epoch", card.epoch.to_string()),
		],
		entity_tag: active_entity.to_owned(),
		pin_payload: QuotedArtifact {
			kind:       QuotedSourceKind::UnitNode,
			reference:  format!("aidlcx/active/{id}/intent.json"),
			line_start: None,
			line_end:   None,
			label:      format!("Intent, {id}"),
			excerpt:    purpose.to_owned(),
			entity_tag: active_entity.to_owned(),
		},
	})
}

/// A Jira key is known by its shape alone: nothing here reads the issue.
/// Pinned, it goes to the agent with the work this window follows.
fn jira_key(
	text: &str,
	snapshot: &CanonicalAidlcxSnapshot,
	active_entity: &str,
) -> Option<InstGlimpse> {
	let key = text.to_ascii_uppercase();
	let number = key.strip_prefix("RBC-")?;
	if !(2..=6).contains(&number.len()) || !number.chars().all(|c| c.is_ascii_digit()) {
		return None;
	}
	let work = card_of(snapshot);
	Some(InstGlimpse {
		kind:        InstTokenKind::RbcJiraKey,
		token:       key.clone(),
		title:       key.clone(),
		subtitle:    String::from("Aiden hasn’t read this issue"),
		conflict:    false,
		detail:      work.map_or_else(String::new, |_| {
			String::from("Pinned to Run, it goes to the agent as part of the work open here.")
		}),
		fields:      work.map_or_else(Vec::new, |c| {
			vec![
				("Work", c.title.clone()),
				("Status", team::standing(c).0),
				("Contract", c.contract_digest_short.clone()),
			]
		}),
		entity_tag:  active_entity.to_owned(),
		pin_payload: QuotedArtifact {
			kind:       QuotedSourceKind::CanvasNode,
			reference:  format!("https://jira.rbc.com/browse/{key}"),
			line_start: None,
			line_end:   None,
			label:      format!("Jira key, {key}"),
			excerpt:    work.map_or_else(
				|| String::from("Not linked to any work"),
				|c| format!("Linked to {} (sha256:{})", c.intent_id, c.contract_digest_short),
			),
			entity_tag: active_entity.to_owned(),
		},
	})
}

/// Draws the card that shows, or takes it down. The tab overview and Settings
/// have the panel to themselves; it is back once they close.
pub(super) fn render(app: &mut Aiden) {
	let covered = peek::level(app) != peek::Level::Closed || prefs::is_open(app);
	let runs = present(app);
	let click = || keymap::modifier_label(Modifiers { primary: true, ..Modifiers::default() });
	let root = app.studio.glimpse_root;
	let card = app.studio.card().filter(|_| !covered);
	let kept = card.is_some_and(|(_, kept)| kept);
	let low = card.is_some_and(|(card, _)| card.low);
	let says = card.map(|(card, _)| &card.says);
	// What a Jira key goes to the agent with says nothing where it can't be
	// pinned.
	let about = runs || says.is_some_and(|g| g.kind != InstTokenKind::RbcJiraKey);
	let doc = &mut app.ui;
	ui!(patch doc, root =>
		<aside id="ad-glimpse" class:kept={kept} class:low={low} role={if kept { "dialog" } else { "tooltip" }}
			aria-label={says.map_or("", |g| g.title.as_str())} hidden={says.is_none()}>
			if let Some(g) = says {
				<p class="pg-dim">{g.kind.name()}</p>
				<p class="pg-h2">{g.title.as_str()}</p>
				<p class="pg-dim" class:stop={g.conflict}>{g.subtitle.as_str()}</p>
				if about && !g.detail.is_empty() { <p class="pg-copy">{g.detail.as_str()}</p> }
				if about && !g.fields.is_empty() {
					<div class="ad-facts">{|doc, parent| page::facts(doc, parent, &g.fields)}</div>
				}
				if kept {
					<div class="pg-acts">
						if runs {
							<button class="btn sm" type="button" on:click={StudioAction::PinArtifact(g.pin_payload.clone())}>"Pin to Run"</button>
						}
						<button class="btn sm" type="button" on:click={StudioAction::DismissGlimpse}>"Close"</button>
					</div>
				} else {
					<p class="ad-keep">{format!("{}-click to keep this open", click())}</p>
				}
			}
		</aside>
	);
}
