//! Desk: the loudest signal is the title, in the words its feed gave it, with
//! the one press that stops it. The others wait at the page's foot, the
//! strongest first; pressing one brings it up.

use aiden_aidlcx_view::CalmSignalCard;
use aiden_ui::{NodeId, ui};

use super::{
	Studio, StudioAction, make_signal_pin,
	page::{self, Dot, Fold},
};
use crate::view::Aiden;

fn loudness(card: &CalmSignalCard) -> u8 {
	match card.severity.as_str() {
		"alert" => 2,
		"watch" => 1,
		_ => 0,
	}
}

/// The signal the page is about: the one the reader brought up, else the
/// loudest still live.
fn lead<'a>(signals: &'a [CalmSignalCard], open: Option<&str>) -> Option<&'a CalmSignalCard> {
	signals
		.iter()
		.find(|c| Some(c.id.as_str()) == open)
		.or_else(|| {
			signals
				.iter()
				.filter(|c| !c.kill_switch_halted)
				.max_by(|a, b| {
					let lift = a
						.lmd
						.timing_bits_per_rfq
						.total_cmp(&b.lmd.timing_bits_per_rfq);
					loudness(a).cmp(&loudness(b)).then(lift)
				})
		})
		.or_else(|| signals.first())
}

/// Whether the signal that leads alerts and nobody halted it: the page marks
/// it.
pub(super) fn waits(s: &Studio) -> bool {
	lead(&s.desk.signals, s.open_signal.as_deref())
		.is_some_and(|c| c.severity == "alert" && !c.kill_switch_halted)
}

/// What the floor would ask the Workbench for about an instrument.
fn wish(bucket: &str) -> Option<&'static str> {
	match bucket {
		"CAD-PROV-10Y" => Some(
			"Add auction-window volatility filter to 10Y Ontario/Quebec switch alerts before 10:15 \
			 ET.",
		),
		"UK-GILT-5Y" => Some("Mirror 5Y Gilt alert cooldown rule to EU-FRA via Zero-Data Blueprint."),
		_ => None,
	}
}

/// Its lift and how sure that is.
fn lift(card: &CalmSignalCard) -> String {
	let bits = card.lmd.timing_bits_per_rfq;
	if card.lmd.has_verified_timing_lift() {
		format!("{bits:+.2} bits per RFQ, at least {:+.2} with 95% confidence", card.lmd.ci95_low)
	} else {
		format!("{bits:+.2} bits per RFQ, which could be nothing")
	}
}

/// A counterparty without the note its feed adds, and where it trades.
fn whose(card: &CalmSignalCard) -> String {
	let name = card
		.counterparty
		.split(" (")
		.next()
		.unwrap_or(&card.counterparty);
	format!("{name}, {}", page::place(&card.entity))
}

pub(super) fn render(app: &mut Aiden, pane: NodeId) {
	let s = &app.studio;
	let desk = &s.desk;
	let lead = lead(&desk.signals, s.open_signal.as_deref());
	let mut others: Vec<&CalmSignalCard> = desk
		.signals
		.iter()
		.filter(|c| lead.is_some_and(|l| l.id != c.id))
		.collect();
	others.sort_by(|a, b| {
		b.lmd
			.timing_bits_per_rfq
			.total_cmp(&a.lmd.timing_bits_per_rfq)
	});
	let asked = |card: &CalmSignalCard, text: &str| {
		desk
			.intake_queue
			.iter()
			.any(|w| w.signal_ref == card.bucket && w.transcript == text)
	};
	let checks = [
		s.lmd_report.as_ref().map(|r| {
			(
				if r.gate_passed { Dot::Done } else { Dot::Stop },
				format!(
					"The model finds {:+.3} bits in the real feed, at least {:+.3}. In a shuffled feed \
					 it finds {:+.3}.",
					r.signal_timing_bits, r.signal_ci95_low, r.null_timing_bits
				),
			)
		}),
		s.ontology_report.as_ref().map(|r| {
			(
				if r.all_passed { Dot::Done } else { Dot::Stop },
				format!("{} of {} data rules hold.", r.passed_checks, r.total_checks),
			)
		}),
	];

	let doc = &mut app.ui;
	ui!(patch doc, pane =>
		<div class="pg">
			<div class="pg-in">
				<div class="pg-tools"><span>{desk.stale_feed_status.as_str()}</span></div>
				for c in lead.iter().copied(), key = c.id.clone() {
					<header class="pg-head">
						<p class="pg-tag" class:you={c.severity == "alert" && !c.kill_switch_halted} class:stop={c.kill_switch_halted}>{if c.kill_switch_halted {
							format!("{}, halted", c.bucket)
						} else {
							c.bucket.clone()
						}}</p>
						<p class="pg-of">{whose(c)}</p>
						<h1 class="pg-h">{c.headline.as_str()}</h1>
						<p class="pg-say">{lift(c)}</p>
						<div class="pg-acts">
							if c.kill_switch_halted {
								<button class="btn" type="button" on:click={StudioAction::ToggleKillSwitch(c.id.clone())}>"Resume signal"</button>
							} else {
								<button class="btn pg-stop" type="button" on:click={StudioAction::ToggleKillSwitch(c.id.clone())}>"Halt signal"</button>
							}
							<button class="btn" type="button" on:click={StudioAction::PinArtifact(make_signal_pin(&c.id, &c.bucket, &c.headline, &c.entity))}>"Pin to Run"</button>
							if let Some(text) = wish(&c.bucket) {
								<button class="btn" type="button" disabled={asked(c, text)} on:click={StudioAction::RecordVoiceWish {
									signal_ref: c.bucket.clone(),
									transcript: text.to_owned(),
								}}>{if asked(c, text) { "Workbench asked" } else { "Ask the Workbench" }}</button>
							}
							<span class="pg-aside">{c.sources.replace(" · ", ", ")}</span>
						</div>
					</header>
				}

				<div class="pg-folds">
					for c in lead.iter().copied(), key = c.id.clone() {
						<div>
							<div>{|doc, parent| page::fold(doc, parent, Fold::Evidence, s.opened(Fold::Evidence), "Evidence")}</div>
							if s.opened(Fold::Evidence) {
								<div class="pg-body">
									{|doc, parent| page::facts(doc, parent, &[
										("Timing", format!("{:+.2} bits per RFQ, at least {:+.2}", c.lmd.timing_bits_per_rfq, c.lmd.ci95_low)),
										("Client’s usual trades", format!("{:+.2} bits per RFQ", c.lmd.static_bits_per_rfq)),
										("Record", c.lmd.class_a_provenance.clone()),
									])}
									if let Some(text) = wish(&c.bucket) { <p class="pg-under">{format!("The Workbench would be asked: {text}")}</p> }
								</div>
							}
						</div>
					}
					<div>{|doc, parent| page::fold(doc, parent, Fold::Digest, s.opened(Fold::Digest), "Since 08:40")}</div>
					if s.opened(Fold::Digest) {
						<div class="pg-body"><p class="pg-copy">"Two desks reconciled overlapping inquiries in the 10‑year provincials and the 5‑year gilt. The 10‑year bund only repeats what its client usually trades."</p></div>
					}
					<div>{|doc, parent| page::fold(doc, parent, Fold::Checks, s.opened(Fold::Checks), "Checks")}</div>
					if s.opened(Fold::Checks) {
						<div class="pg-body">
							for (n, (dot, text)) in checks.into_iter().flatten().enumerate(), key = n {
								<div class="pg-row">
									<span class={dot.class()} role="img" aria-label={dot.label()}/>
									<span class="pg-t">{text}</span>
								</div>
							}
							<div class="pg-acts">
								<button class="btn sm" type="button" on:click={StudioAction::RunLmdAndOntology}>"Check the model and its data"</button>
								<button class="btn sm" type="button" on:click={StudioAction::SimulateDlpTransfer {
									src: String::from("UK-LDN"),
									dst: String::from("EU-FRA"),
								}}>"Test the ring-fence"</button>
							</div>
						</div>
					}
					if let Some((habit, real)) = examples(&desk.signals) {
						<div>{|doc, parent| page::fold(doc, parent, Fold::Coach, s.opened(Fold::Coach), "How a signal is tested")}</div>
						if s.opened(Fold::Coach) {
							{|doc, parent| page::steps(doc, parent, &tested(habit, real))}
						}
					}
				</div>

				<div class="pg-signals">
					for c in others, key = c.id.clone() {
						<button class="pg-other" type="button" on:click={StudioAction::OpenSignal(c.id.clone())}>
							<span class="pg-h2">{c.bucket.as_str()}</span>
							<span class="pg-under">{whose(c)}</span>
							<span class="pg-num" class:faint={!c.lmd.has_verified_timing_lift() || c.kill_switch_halted}>{format!("{:+.2}", c.lmd.timing_bits_per_rfq)}</span>
							if c.kill_switch_halted {
								<span class="pg-dim stop">"Halted"</span>
							} else {
								<span class="pg-dim">{c.headline.as_str()}</span>
							}
						</button>
					}
				</div>
			</div>
		</div>
	);
}

/// The signal that says least beyond its client's habits and the one that says
/// most: what the page explains the test on.
fn examples(signals: &[CalmSignalCard]) -> Option<(&CalmSignalCard, &CalmSignalCard)> {
	let lift = |a: &&CalmSignalCard, b: &&CalmSignalCard| {
		a.lmd
			.timing_bits_per_rfq
			.total_cmp(&b.lmd.timing_bits_per_rfq)
	};
	let habit = signals
		.iter()
		.filter(|c| !c.lmd.has_verified_timing_lift())
		.min_by(lift)?;
	let real = signals
		.iter()
		.filter(|c| c.lmd.has_verified_timing_lift())
		.max_by(lift)?;
	Some((habit, real))
}

/// How a signal is tested, in the numbers of those two.
fn tested(habit: &CalmSignalCard, real: &CalmSignalCard) -> [(&'static str, String); 3] {
	[
		(
			"What the client usually trades",
			format!(
				"That alone gives {} a score of {:+.2} bits per RFQ. Moving the chat to another time \
				 changes nothing, so it proves nothing.",
				habit.bucket, habit.lmd.static_bits_per_rfq
			),
		),
		(
			"What the timing adds",
			format!(
				"A chat that really comes before a trade loses its worth when it is moved. For {} the \
				 timing adds {:+.2}, which could be nothing.",
				habit.bucket, habit.lmd.timing_bits_per_rfq
			),
		),
		(
			"What stands",
			format!(
				"{} gains {:+.2} from timing, at least {:+.2} with 95% confidence. Its chat says more \
				 than its history.",
				real.bucket, real.lmd.timing_bits_per_rfq, real.lmd.ci95_low
			),
		),
	]
}

#[cfg(test)]
mod tests {
	use aiden_aidlcx_view::DeskState;

	use super::*;

	#[test]
	fn the_loudest_live_signal_leads_until_another_is_brought_up() {
		let mut signals = DeskState::default().signals;
		let id = |signals: &[CalmSignalCard], open| lead(signals, open).map(|c| c.bucket.clone());
		assert_eq!(id(&signals, None).as_deref(), Some("UK-GILT-5Y"));
		assert_eq!(id(&signals, Some("sig-us-ig-corp")).as_deref(), Some("US-IG-CORP-7Y"));

		for c in &mut signals {
			c.kill_switch_halted = c.severity == "alert";
		}
		assert_eq!(id(&signals, None).as_deref(), Some("CAD-PROV-10Y"));
		// One the reader halted stays up, to be resumed.
		assert_eq!(id(&signals, Some("sig-uk-gilt-5y")).as_deref(), Some("UK-GILT-5Y"));
		assert!(id(&[], None).is_none());
	}
}
