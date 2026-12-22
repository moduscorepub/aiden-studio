// The brand's status colours (docs/src/styles/variables.md), for the
// activity's views.
import SwiftUI

/// The kit's status tokens resolved for one appearance.
struct AidenPalette {
	/// `--live`: running.
	let live: Color
	/// `--ok`: finished.
	let ok: Color
	/// `--warn`: waiting for the user.
	let warn: Color
	/// `--bad`: failed, and the destructive answer.
	let bad: Color
	/// `--ok-fill`: `--ok` darkened to carry white text.
	let okFill: Color
	/// `--bad-fill`: `--bad` darkened likewise.
	let badFill: Color
	/// `--live-fill`: `--live` darkened likewise.
	let liveFill: Color
	/// Subtle track fill for progress bars and neutral pills.
	let track: Color
	/// Hairline stroke for bordered capsules and metric pills.
	let pillStroke: Color
	/// Circular badge fill behind a vendor glyph.
	let avatarFill: Color
	/// Background cutout ring behind overlapping avatars.
	let cutout: Color
	private let dark: Bool

	/// The tokens' values for `scheme`.
	init(_ scheme: ColorScheme) {
		dark = scheme == .dark
		live = Color(hex: 0xA86AF4)
		ok = Color(hex: dark ? 0x3ECF8E : 0x2FAE74)
		warn = Color(hex: dark ? 0xF5A524 : 0xD98A0B)
		bad = Color(hex: dark ? 0xFF6166 : 0xE5484D)
		okFill = Color(hex: dark ? 0x137348 : 0x167A4D)
		badFill = Color(hex: dark ? 0xB52C35 : 0xBF3038)
		liveFill = Color(hex: dark ? 0x6D37B5 : 0x7540BD)
		track = Color.primary.opacity(dark ? 0.14 : 0.10)
		pillStroke = Color.primary.opacity(dark ? 0.18 : 0.14)
		avatarFill = Color(hex: dark ? 0x1C1C20 : 0xF4F4F6)
		cutout = Color(hex: dark ? 0x0B0B0D : 0xFFFFFF)
	}

	/// The colour of small text that says `phase`: the tone on a dark
	/// surface, its darker fill on a light one, where the tone is too pale
	/// to read.
	func ink(_ phase: AidenActivityPhase) -> Color {
		if dark {
			return tone(phase)
		}
		return switch phase {
		case .working: liveFill
		case .waiting: warn
		case .finished: okFill
		case .failed: badFill
		}
	}

	/// The colour that says `phase`.
	func tone(_ phase: AidenActivityPhase) -> Color {
		switch phase {
		case .working: live
		case .waiting: warn
		case .finished: ok
		case .failed: bad
		}
	}

	/// The accent colour for a canonical provider name, falling back to
	/// ``tone(_:)`` when unknown.
	func vendorColor(_ vendor: String, phase: AidenActivityPhase) -> Color {
		switch vendor.lowercased() {
		case "anthropic": Color(hex: dark ? 0xD97757 : 0xC25E3A)
		case "openai": Color(hex: dark ? 0x10A37F : 0x0B8767)
		case "google": Color(hex: dark ? 0x5E9BFF : 0x2563EB)
		case "xai": Color(hex: dark ? 0xE5E7EB : 0x374151)
		case "deepseek": Color(hex: dark ? 0x6B8CFF : 0x3B5CE6)
		case "mistral": Color(hex: dark ? 0xFF9E2C : 0xD97706)
		case "meta": Color(hex: dark ? 0x3B82F6 : 0x1D4ED8)
		case "qwen": Color(hex: dark ? 0x8B5CF6 : 0x6D28D9)
		default: tone(phase)
		}
	}
}

private extension Color {
	/// An sRGB colour from `0xRRGGBB`.
	init(hex: UInt32) {
		self.init(
			.sRGB, red: Double(hex >> 16 & 0xFF) / 255, green: Double(hex >> 8 & 0xFF) / 255,
			blue: Double(hex & 0xFF) / 255)
	}
}
