// The pieces the activity's presentations share: the timer, the status chip,
// the stale note and the answer buttons.
import AppIntents
import SwiftUI
import WidgetKit

/// Time elapsed since a date, ticking on its own: the system redraws it, no
/// update is pushed for it. It takes the width of its widest reading and
/// stays right-aligned in it, so its neighbours do not move as it counts.
struct Elapsed: View {
	/// When the count began.
	let since: Date

	/// Whether the reading has, or soon gains, an hours field: ten minutes of
	/// margin for a view drawn before the hour and still on screen after it.
	static func showsHours(since: Date) -> Bool {
		Date().timeIntervalSince(since) > 50 * 60
	}

	var body: some View {
		Text(Self.showsHours(since: since) ? "0:00:00" : "00:00")
			.hidden()
			.overlay(alignment: .trailing) {
				Text(timerInterval: since...since.addingTimeInterval(86_400), countsDown: false)
					.multilineTextAlignment(.trailing)
					.lineLimit(1)
					.minimumScaleFactor(0.7)
					.contentTransition(.numericText())
			}
			.monospacedDigit()
	}
}

/// The phase and its count as a capsule in the phase's colour; filled when an
/// agent waits, the one state the eye must not miss.
struct StatusChip: View {
	/// What it says, such as `2 working`.
	let text: String
	/// The phase it colours for.
	let phase: AidenActivityPhase
	/// The appearance's colours.
	let palette: AidenPalette

	var body: some View {
		let tone = palette.tone(phase)
		Text(text)
			.font(.caption.weight(.semibold))
			.lineLimit(1)
			.foregroundStyle(phase == .waiting ? Color.black.opacity(0.88) : palette.ink(phase))
			.padding(.horizontal, 7)
			.padding(.vertical, 2.5)
			.background(
				phase == .waiting ? tone : tone.opacity(0.16),
				in: RoundedRectangle(cornerRadius: 6, style: .continuous)
			)
			.fixedSize()
	}
}

/// One line that says who: the agent's label and its host, between a leading
/// view and a trailing one. What does not fit goes in this order: the note,
/// the host, then whole words from the label's end, so nothing is cut inside
/// a word while a word boundary is left to cut at.
struct WhoRow<Lead: View, Tail: View>: View {
	/// What to show.
	let scene: ActivityScene
	/// A note before the trailing view, the first thing to go.
	var note: String?
	/// What stands before the name, such as the mark.
	@ViewBuilder var lead: Lead
	/// What stands at the trailing edge, such as the status chip.
	@ViewBuilder var tail: Tail

	var body: some View {
		let name = scene.label ?? scene.host ?? "Aiden"
		let place = scene.label == nil ? nil : scene.host
		let cuts = wordCuts(name)
		ViewThatFits(in: .horizontal) {
			if let place, let note {
				row(named(name, on: place).fixedSize(), note: note)
			}
			if let place {
				row(named(name, on: place).fixedSize(), note: nil)
			}
			row(named(name, on: nil).fixedSize(), note: nil)
			ForEach(cuts, id: \.self) { cut in
				row(named(cut, on: nil).fixedSize(), note: nil)
			}
			row(named(name, on: nil), note: nil)
		}
		.font(.footnote)
		.lineLimit(1)
	}

	private func named(_ name: String, on place: String?) -> Text {
		let name = Text(name).fontWeight(.semibold)
		guard let place else {
			return name
		}
		return Text("\(name)\(Text(" on \(place)").foregroundStyle(.secondary))")
	}

	private func row(_ name: some View, note: String?) -> some View {
		HStack(spacing: 6) {
			lead
			name
			Spacer(minLength: 8)
			if let note {
				Text(note).font(.caption).foregroundStyle(.secondary).fixedSize()
			}
			tail
		}
	}
}

/// What the agent is doing or asking, on at most two lines. Text that needs
/// more is cut after a whole word; a single word longer than both lines is
/// left to the system's truncation. The text as the system would cut it
/// takes the place, one line or two, and the longest cut that fits there is
/// drawn over it.
struct MessageText: View {
	/// What to show.
	let scene: ActivityScene

	/// More characters than two lines hold at any size the activity uses: a
	/// longer cut is not worth offering.
	private static let longestCut = 110

	var body: some View {
		let text = collapsed(scene.message)
		Text(text)
			.lineLimit(2)
			.frame(maxWidth: .infinity, alignment: .leading)
			.hidden()
			.overlay(alignment: .topLeading) {
				ViewThatFits(in: .vertical) {
					Text(text)
					ForEach(wordCuts(text, longest: Self.longestCut), id: \.self) { cut in
						Text(cut)
					}
					Text(text).lineLimit(2)
				}
			}
			.font(.callout.weight(scene.phase == .waiting ? .medium : .regular))
			.foregroundStyle(scene.phase == .working ? .secondary : .primary)
	}
}

/// How long ago the host last said anything, for a stale activity. The
/// reading keeps itself current; like the timer it asks for all the width
/// there is, so its reading as of now, with room for a digit more, holds its
/// place.
struct LastSeen: View {
	/// When the host produced the state shown, if it said.
	let date: Date?

	var body: some View {
		if let date {
			Text("Last seen \(date.formatted(.relative(presentation: .numeric, unitsStyle: .wide)))0")
				.hidden()
				.overlay(alignment: .trailing) {
					Group {
						if #available(iOS 18.0, *) {
							Text("Last seen \(Text(.currentDate, format: .reference(to: date, allowedFields: [.day, .hour, .minute], maxFieldCount: 1)))")
						} else {
							Text("Last seen \(date, style: .relative) ago")
						}
					}
					.multilineTextAlignment(.trailing)
					.minimumScaleFactor(0.7)
				}
		} else {
			Text("Not responding")
		}
	}
}

/// Interactive answer buttons for an approval, scoped approval or question.
/// Deny performs on a locked device; Allow and option picks ask for unlock.
@available(iOS 17.2, *)
struct AnswerButtons: View {
	/// The grant of the host that asked.
	let grant: String
	/// The prompt to answer.
	let ask: AidenActivityText.Ask
	/// The appearance's colours.
	let palette: AidenPalette
	/// The buttons' height.
	var height: CGFloat = 44
	/// Continuous corner radius (concentric to Lock Screen or Expanded Island).
	var cornerRadius: CGFloat = 12

	var body: some View {
		if let askID = ask.id, !askID.isEmpty {
			if ask.kind == .question, !ask.options.isEmpty {
				questionButtons(askID: askID)
			} else if !ask.options.isEmpty {
				optionPermissionButtons(askID: askID)
			} else if ask.scopes {
				scopedApprovalButtons(askID: askID)
			} else {
				classicApprovalButtons(askID: askID)
			}
		}
	}

	private func questionButtons(askID: String) -> some View {
		let choices = Array(ask.options.prefix(3))
		return HStack(spacing: 8) {
			ForEach(Array(choices.enumerated()), id: \.offset) { index, option in
				Button(intent: AidenAnswerIntent(grant: grant, ask: askID, answer: "opt:\(index)")) {
					Text(option)
						.minimumScaleFactor(0.85)
						.padding(.horizontal, 8)
				}
				.buttonStyle(
					AnswerButtonStyle(
						fill: index == 0 ? palette.warn : palette.track,
						ink: index == 0 ? Color.black.opacity(0.88) : .primary,
						height: height,
						cornerRadius: cornerRadius))
				.accessibilityHint("Answers \(option)")
			}
		}
	}

	private func optionPermissionButtons(askID: String) -> some View {
		let choices = Array(ask.options.prefix(3))
		return HStack(spacing: 8) {
			ForEach(Array(choices.enumerated()), id: \.offset) { index, option in
				let denyLike = Self.isDenyLike(option)
				Button(intent: AidenAnswerIntent(grant: grant, ask: askID, answer: "opt:\(index)")) {
					Text(option)
						.minimumScaleFactor(0.85)
						.padding(.horizontal, 8)
				}
				.buttonStyle(
					AnswerButtonStyle(
						fill: denyLike ? palette.bad.opacity(0.24) : (index == 0 ? palette.okFill : palette.track),
						ink: denyLike ? palette.ink(.failed) : (index == 0 ? .white : .primary),
						height: height,
						cornerRadius: cornerRadius))
				.accessibilityHint("Selects \(option)")
			}
		}
	}

	private func scopedApprovalButtons(askID: String) -> some View {
		HStack(spacing: 8) {
			Button(intent: AidenDenyIntent(grant: grant, ask: askID)) {
				Text("Deny")
			}
			.buttonStyle(
				AnswerButtonStyle(
					fill: palette.bad.opacity(0.26), ink: palette.ink(.failed),
					height: height, cornerRadius: cornerRadius))
			.accessibilityHint("Denies the agent's request")
			Button(intent: AidenAnswerIntent(grant: grant, ask: askID, answer: "allow-once")) {
				Text("Once")
			}
			.buttonStyle(
				AnswerButtonStyle(
					fill: palette.okFill, ink: .white, height: height, cornerRadius: cornerRadius))
			.accessibilityHint("Allows the agent's request once")
			Button(intent: AidenAnswerIntent(grant: grant, ask: askID, answer: "allow-session")) {
				Text("Session")
			}
			.buttonStyle(
				AnswerButtonStyle(
					fill: palette.ok.opacity(0.22), ink: palette.ink(.finished),
					height: height, cornerRadius: cornerRadius))
			.accessibilityHint("Allows the agent's request for this session")
		}
	}

	private func classicApprovalButtons(askID: String) -> some View {
		HStack(spacing: 10) {
			Button(intent: AidenDenyIntent(grant: grant, ask: askID)) {
				Text("Deny")
			}
			.buttonStyle(
				AnswerButtonStyle(
					fill: palette.bad.opacity(0.26), ink: palette.ink(.failed),
					height: height, cornerRadius: cornerRadius))
			.accessibilityHint("Denies the agent's request")
			Button(intent: AidenAnswerIntent(grant: grant, ask: askID, answer: "allow-once")) {
				Text("Allow")
			}
			.buttonStyle(
				AnswerButtonStyle(
					fill: palette.okFill, ink: .white, height: height, cornerRadius: cornerRadius))
			.accessibilityHint("Allows the agent's request once")
		}
	}

	private static func isDenyLike(_ option: String) -> Bool {
		let lower = option.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
		return lower.hasPrefix("deny") || lower.hasPrefix("cancel") || lower.hasPrefix("reject") || lower == "no"
	}
}

/// Borderless, flat-tinted button style for Deny, Allow and question options.
private struct AnswerButtonStyle: ButtonStyle {
	let fill: Color
	let ink: Color
	let height: CGFloat
	let cornerRadius: CGFloat

	func makeBody(configuration: Configuration) -> some View {
		let shape = RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
		configuration.label
			.font(.subheadline.weight(.semibold))
			.foregroundStyle(ink)
			.lineLimit(1)
			.frame(maxWidth: .infinity, minHeight: height)
			.background(fill, in: shape)
			.contentShape(shape)
			.opacity(configuration.isPressed ? 0.6 : 1)
	}
}

/// Single-line per-agent lane for multi-agent working views.
struct AgentLane: View {
	let agent: AidenActivityText.Agent
	let palette: AidenPalette

	var body: some View {
		let color = palette.vendorColor(agent.vendor, phase: agent.phase)
		let name = !agent.model.isEmpty ? agent.model : (!agent.app.isEmpty ? agent.app : "Agent")
		HStack(spacing: 5) {
			Circle()
				.fill(color)
				.frame(width: 6, height: 6)
			Text(name)
				.font(.caption.weight(.semibold))
				.lineLimit(1)
				.fixedSize()
			if agent.subs > 0 {
				Text("×\(agent.subs)")
					.font(.caption2.weight(.semibold))
					.monospacedDigit()
					.foregroundStyle(color)
					.fixedSize()
			}
			if !agent.step.isEmpty {
				Text(agent.step)
					.font(.caption2)
					.foregroundStyle(.secondary)
					.lineLimit(1)
					.truncationMode(.tail)
			}
			Spacer(minLength: 4)
			if let progress = agent.progress {
				let clamped = min(max(progress, 0), 100)
				ZStack(alignment: .leading) {
					Capsule().fill(palette.track)
					Capsule()
						.fill(color)
						.frame(width: max(4, 30 * CGFloat(clamped) / 100))
				}
				.frame(width: 30, height: 4)
			}
			if let tokens = agent.tokens {
				Text(ActivityScene.formatTokens(tokens))
					.font(.caption2.weight(.medium))
					.monospacedDigit()
					.foregroundStyle(.secondary)
					.contentTransition(.numericText())
					.fixedSize()
			}
		}
	}
}

/// Crisp, borderless typographic stat strip for finished-turn receipts that
/// drops trailing metrics cleanly before overflowing narrow widths.
struct ReceiptRow: View {
	let done: AidenActivityText.Done
	let palette: AidenPalette

	var body: some View {
		let hasDiff = done.added > 0 || done.removed > 0 || done.files > 0
		let duration = done.durationS > 0 ? ActivityScene.formatDuration(done.durationS) : nil
		let tokens = done.tokens > 0 ? "\(ActivityScene.formatTokens(done.tokens)) tok" : nil
		let cost = done.cents > 0 ? ActivityScene.formatCost(cents: done.cents) : nil
		ViewThatFits(in: .horizontal) {
			row(diff: hasDiff, duration: duration, tokens: tokens, cost: cost)
			row(diff: hasDiff, duration: duration, tokens: tokens, cost: nil)
			row(diff: hasDiff, duration: duration, tokens: nil, cost: nil)
			row(diff: hasDiff, duration: nil, tokens: nil, cost: nil)
		}
	}

	private func row(diff: Bool, duration: String?, tokens: String?, cost: String?) -> some View {
		let extras = [duration, tokens, cost].compactMap { $0 }
		return HStack(spacing: 6) {
			if diff {
				diffText
			}
			ForEach(Array(extras.enumerated()), id: \.offset) { index, value in
				if diff || index > 0 {
					Text("·")
						.foregroundStyle(.tertiary)
				}
				Text(value)
					.foregroundStyle(.secondary)
			}
		}
		.font(.caption.weight(.medium))
		.monospacedDigit()
		.lineLimit(1)
		.fixedSize()
	}

	private var diffText: some View {
		HStack(spacing: 4) {
			if done.added > 0 || done.removed > 0 {
				Text("+\(done.added)").foregroundStyle(palette.ink(.finished)).fontWeight(.semibold)
				Text("−\(done.removed)").foregroundStyle(palette.ink(.failed)).fontWeight(.semibold)
			}
			if done.files > 0 {
				if done.added > 0 || done.removed > 0 {
					Text("·").foregroundStyle(.tertiary)
				}
				Text("\(done.files) \(done.files == 1 ? "file" : "files")")
					.foregroundStyle(.secondary)
			}
		}
	}
}
