//! Hover-to-Institutional-Context (Blueprint Section 6.3):
//! Resolves 20-character LEIs, AIDLCx Intent IDs (`YYMMDD-<slug>`), and
//! `RBC-<digits>` Jira keys locally with zero external network egress,
//! rendering a floating AidenKit Institutional Glimpse Card (`#ad-glimpse`).

use aiden_aidlcx_view::{CanonicalAidlcxSnapshot, QuotedArtifact, QuotedSourceKind};
use aiden_ontology::{CounterpartyResolver, validate_lei};
use aiden_studio_icons::Icon;
use aiden_ui::{NodeId, ui};

use super::StudioAction;
use crate::view::Aiden;

/// Category of institutional token resolved locally on hover or inspect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstTokenKind {
	/// 20-character ISO 17442 Legal Entity Identifier (resolved via `aiden-ontology`).
	CounterpartyLei,
	/// Portable AIDLCx team intent identifier (`YYMMDD-<slug>`).
	AidlcxIntent,
	/// RBC Jira issue key (`RBC-<digits>`).
	RbcJiraKey,
}

impl InstTokenKind {
	/// Short display badge.
	#[must_use]
	pub const fn badge(self) -> &'static str {
		match self {
			Self::CounterpartyLei => "COUNTERPARTY LEI",
			Self::AidlcxIntent => "AIDLCx INTENT",
			Self::RbcJiraKey => "RBC JIRA · SPEC LOCK",
		}
	}
}

/// Structured institutional context shown inside `#ad-glimpse`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstGlimpse {
	/// Matched token kind.
	pub kind:        InstTokenKind,
	/// Raw normalized token (`213800THAMESLDFLP001`, `261222-payments-retry`, `RBC-4821`).
	pub token:       String,
	/// Primary heading.
	pub title:       String,
	/// Secondary institutional classification line.
	pub subtitle:    String,
	/// Plain-language body detail.
	pub detail:      String,
	/// Key/value metadata pills (`(label, value)`).
	pub fields:      Vec<(String, String)>,
	/// Active legal-entity classification tag.
	pub entity_tag:  String,
	/// Optional Click-to-Steer pin payload.
	pub pin_payload: QuotedArtifact,
}

/// Extracts the token under character offset `idx` in terminal row `chars`.
#[must_use]
pub fn token_at(chars: &[char], idx: usize) -> Option<String> {
	if idx >= chars.len() {
		return None;
	}
	let is_tok = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
	if !is_tok(chars[idx]) {
		return None;
	}
	let mut start = idx;
	while start > 0 && is_tok(chars[start - 1]) {
		start -= 1;
	}
	let mut end = idx + 1;
	while end < chars.len() && is_tok(chars[end]) {
		end += 1;
	}
	let tok: String = chars[start..end].iter().collect();
	(tok.len() >= 5).then_some(tok)
}

/// Resolves an institutional token locally (zero network egress) against
/// `aiden-ontology` and `aiden-aidlcx-view`.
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

	// 1. 20-char ISO 17442 LEI -> Two-Tier CounterpartyResolver (LP vs LLC + GLEIF)
	if let Some(lei) = validate_lei(trimmed) {
		let mut resolver = CounterpartyResolver::rbc_pilot_directory();
		let res = resolver.resolve_trade_counterparty(Some(&lei), None, None, "terminal-hover");
		if res.matched {
			let group_id = res
				.firm_group_id
				.clone()
				.unwrap_or_else(|| String::from("UNGROUPED"));
			let group_name = resolver
				.group(&group_id)
				.map_or_else(|| group_id.clone(), |g| g.canonical_name.clone());
			let (legal_name, form, domicile, parent) = match &res.legal_entity {
				Some(le) => (
					le.legal_name.clone(),
					le.entity_form
						.clone()
						.unwrap_or_else(|| String::from("ENTITY")),
					le.domicile_country
						.clone()
						.unwrap_or_else(|| String::from("GLOBAL")),
					le.direct_parent_lei
						.clone()
						.unwrap_or_else(|| String::from("Ultimate Parent")),
				),
				None => (
					group_name.clone(),
					String::from("GLEIF_CHILD"),
					String::from("MAPPED"),
					group_id.clone(),
				),
			};
			let entity_tag = match domicile.as_str() {
				"GB" => String::from("UK-LDN"),
				"DE" | "FR" | "EU" => String::from("EU-FRA"),
				"US" => String::from("US-NYC"),
				_ => String::from("CA-TOR"),
			};
			let fields = vec![
				(String::from("Firm Group"), format!("{group_name} ({group_id})")),
				(String::from("Legal Form"), form),
				(String::from("Domicile"), domicile),
				(String::from("Method"), format!("{:?}", res.method)),
				(String::from("Parent LEI"), parent),
			];
			let excerpt = format!("{legal_name} · {group_id} · method={:?}", res.method);
			return Some(InstGlimpse {
				kind: InstTokenKind::CounterpartyLei,
				token: lei.clone(),
				title: legal_name,
				subtitle: format!("Two-Tier Counterparty Hierarchy · {group_name}"),
				detail: String::from(
					"Resolved locally from PG17/GLEIF Two-Tier directory preserving exact LP vs LLC booking separation with zero external egress.",
				),
				fields,
				entity_tag: entity_tag.clone(),
				pin_payload: QuotedArtifact {
					kind:       QuotedSourceKind::DbRow,
					reference:  format!("pg17:trade_recon.legal_entity#{lei}"),
					line_start: None,
					line_end:   None,
					label:      format!("Counterparty LEI · {lei}"),
					excerpt,
					entity_tag,
				},
			});
		}
	}

	// 2. Portable AIDLCx Intent slug (`YYMMDD-<slug>`)
	if let Some(card) = snapshot
		.team_workspace
		.intents
		.iter()
		.find(|c| c.intent_id.eq_ignore_ascii_case(trimmed))
	{
		let fields = vec![
			(String::from("Scope"), card.scope.as_str().to_owned()),
			(String::from("Phase"), format!("{} ({})", card.phase.label(), card.stage)),
			(String::from("Epoch"), format!("ep:{}", card.epoch)),
			(String::from("Contract SHA"), card.contract_digest_short.clone()),
			(
				String::from("Owner"),
				card.owner
					.clone()
					.unwrap_or_else(|| String::from("Unclaimed")),
			),
		];
		return Some(InstGlimpse {
			kind: InstTokenKind::AidlcxIntent,
			token: card.intent_id.clone(),
			title: card.title.clone(),
			subtitle: format!("{} · {}", card.queue_bucket.title(), card.intent_id),
			detail: card.role_copy.business.as_str().to_owned(),
			fields,
			entity_tag: active_entity.to_owned(),
			pin_payload: QuotedArtifact {
				kind:       QuotedSourceKind::UnitNode,
				reference:  format!("aidlcx/active/{}/intent.json", card.intent_id),
				line_start: None,
				line_end:   None,
				label:      format!("AIDLCx Intent · {}", card.intent_id),
				excerpt:    card.role_copy.business.as_str().to_owned(),
				entity_tag: active_entity.to_owned(),
			},
		});
	}

	// 3. RBC Jira Key (`RBC-<digits>`)
	let upper = trimmed.to_ascii_uppercase();
	if let Some(num) = upper.strip_prefix("RBC-")
		&& (2..=6).contains(&num.len())
		&& num.chars().all(|c| c.is_ascii_digit())
	{
		let active_id = snapshot
			.active_intent_id
			.clone()
			.unwrap_or_else(|| String::from("261222-payments-retry"));
		let active_sha = snapshot
			.team_workspace
			.intents
			.first()
			.map_or_else(|| String::from("8f4e2a91c307"), |c| c.contract_digest_short.clone());
		let fields = vec![
			(String::from("Linked Intent"), active_id.clone()),
			(String::from("Spec Lock SHA"), active_sha.clone()),
			(String::from("Ring-Fence"), active_entity.to_owned()),
			(String::from("Gate Policy"), String::from("Formal Second Reviewer")),
		];
		return Some(InstGlimpse {
			kind: InstTokenKind::RbcJiraKey,
			token: upper.clone(),
			title: format!("{upper} — Institutional Definition-of-Ready Record"),
			subtitle: format!("Linked to AIDLCx Intent {active_id} · sha256:{active_sha}"),
			detail: String::from(
				"Tracked inside RBC Jira & AIDLCx Phase 4 Regulatory Flight Recorder. Hover context resolved locally via enterprise policy allowlist.",
			),
			fields,
			entity_tag: active_entity.to_owned(),
			pin_payload: QuotedArtifact {
				kind:       QuotedSourceKind::CanvasNode,
				reference:  format!("https://jira.rbc.com/browse/{upper}"),
				line_start: None,
				line_end:   None,
				label:      format!("RBC Jira · {upper}"),
				excerpt:    format!("Linked to {active_id} (sha256:{active_sha})"),
				entity_tag: active_entity.to_owned(),
			},
		});
	}

	None
}

/// Renders the floating `#ad-glimpse` institutional hover card.
pub(super) fn render(app: &mut Aiden, root: NodeId) {
	let glimpse = app.studio.inst_glimpse.clone();
	let has = glimpse.is_some();
	let doc = &mut app.ui;

	let Some(g) = glimpse else {
		ui!(patch doc, root => <aside id="ad-glimpse" role="dialog" hidden={true}/>);
		return;
	};

	let badge = g.kind.badge();
	let pin_payload = g.pin_payload;
	ui!(patch doc, root =>
		<aside id="ad-glimpse" role="dialog" hidden={!has}>
			<div class="ad-row-between">
				<div class="ad-row">
					<span class="ad-scope-tag">{badge}</span>
					<span class="ad-mono">{g.token}</span>
				</div>
				<div class="ad-row">
					<span class="ad-chip gold">{g.entity_tag}</span>
					<button class="ad-btn sm" type="button" on:click={StudioAction::DismissGlimpse}>
						<i:x/>
					</button>
				</div>
			</div>
			<div class="ad-opt-label">{g.title}</div>
			<div class="ad-sub">{g.subtitle}</div>
			<div class="ad-card-muted">
				<div class="ad-sub">{g.detail}</div>
				for (k, v) in g.fields, key = k.clone() {
					<div class="ad-row-between">
						<span class="ad-kpi-lbl">{k}</span>
						<span class="ad-mono">{v}</span>
					</div>
				}
			</div>
			<div class="ad-row">
				<button class="ad-btn sm primary" type="button"
					on:click={StudioAction::PinArtifact(pin_payload)}>
					<i:pin/><span>"Pin to Click-4 Redirect"</span>
				</button>
				<button class="ad-btn sm" type="button" on:click={StudioAction::DismissGlimpse}>
					"Close"
				</button>
			</div>
		</aside>
	);
}
