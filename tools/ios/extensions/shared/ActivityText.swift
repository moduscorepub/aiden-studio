// What a Live Activity's content state says, which travels sealed: the text
// and, so nobody on the way can change it, the state itself.
//
// Needs ActivityState.swift, KeyStore.swift and Sealed.swift.
import Foundation

/// What a host seals into a content state: its name, the agent's label, what
/// the agent is doing or asking, the approval or question that can be
/// answered, optional per-agent telemetry and finished-turn receipt, and the
/// state the clear members beside the seal repeat. Plaintext JSON, read by
/// member name (version 1 or 2).
public struct AidenActivityText: Decodable, Sendable, Equatable {
	/// The kind of prompt an agent is waiting on.
	public enum AskKind: String, Decodable, Sendable, Equatable {
		case permission
		case question
		case plan
	}

	/// A structured approval or question the agent waits on.
	public struct Ask: Decodable, Sendable, Equatable {
		/// The host's id of this prompt; empty or absent means display-only
		/// (not answerable from the Lock Screen).
		public var id: String?
		/// What kind of prompt this is: permission, question or plan.
		public var kind: AskKind
		/// Summarized question or permission headline.
		public var text: String?
		/// Compact label for narrow surfaces such as the Dynamic Island.
		public var short: String?
		/// Subtitle, diff stat or extra context.
		public var detail: String?
		/// Whether the approval also takes an answer for the whole session.
		public var scopes: Bool
		/// Answer choices for questions or custom approvals.
		public var options: [String]
		/// When the host stops taking an answer, in Unix seconds.
		public var expires: Double?

		private enum CodingKeys: String, CodingKey {
			case id, kind, text, short, detail, scopes, options, expires
		}

		/// Decodes an ask; missing optional fields take sensible defaults.
		public init(from decoder: Decoder) throws {
			let container = try decoder.container(keyedBy: CodingKeys.self)
			id = try container.decodeIfPresent(String.self, forKey: .id)
			let rawKind = try container.decodeIfPresent(String.self, forKey: .kind)
			kind = rawKind.flatMap(AskKind.init(rawValue:)) ?? .permission
			text = try container.decodeIfPresent(String.self, forKey: .text)
			short = try container.decodeIfPresent(String.self, forKey: .short)
			detail = try container.decodeIfPresent(String.self, forKey: .detail)
			scopes = try container.decodeIfPresent(Bool.self, forKey: .scopes) ?? false
			options = try container.decodeIfPresent([String].self, forKey: .options) ?? []
			expires = try container.decodeIfPresent(Double.self, forKey: .expires)
		}
	}

	/// Telemetry for one agent running on the host.
	public struct Agent: Decodable, Sendable, Equatable {
		/// Harness or CLI name, such as `omp` or `claude`.
		public var app: String
		/// Canonical provider name, such as `anthropic` or `openai`.
		public var vendor: String
		/// Short display model name, such as `Opus 4.5`.
		public var model: String
		/// `working`, `waiting`, `finished` or `failed`.
		public var state: String
		/// When this agent's state began, in Unix seconds.
		public var since: Double
		/// Short description of the current step.
		public var step: String
		/// Completion percentage `0...100`, if reported.
		public var progress: Int?
		/// Live token count, if reported.
		public var tokens: UInt64?
		/// Active subagent count.
		public var subs: Int

		private enum CodingKeys: String, CodingKey {
			case app, vendor, model, state, since, step, progress, tokens, subs
		}

		public init(from decoder: Decoder) throws {
			let container = try decoder.container(keyedBy: CodingKeys.self)
			app = try container.decodeIfPresent(String.self, forKey: .app) ?? ""
			vendor = try container.decodeIfPresent(String.self, forKey: .vendor) ?? ""
			model = try container.decodeIfPresent(String.self, forKey: .model) ?? ""
			state = try container.decodeIfPresent(String.self, forKey: .state) ?? AidenActivityPhase.working.rawValue
			since = try container.decodeIfPresent(Double.self, forKey: .since) ?? 0
			step = try container.decodeIfPresent(String.self, forKey: .step) ?? ""
			progress = try container.decodeIfPresent(Int.self, forKey: .progress)
			tokens = try container.decodeIfPresent(UInt64.self, forKey: .tokens)
			subs = try container.decodeIfPresent(Int.self, forKey: .subs) ?? 0
		}

		/// ``state`` as a phase.
		public var phase: AidenActivityPhase {
			AidenActivityPhase(named: state)
		}
	}

	/// Receipt metrics for a finished turn.
	public struct Done: Decodable, Sendable, Equatable {
		/// Lines added.
		public var added: UInt32
		/// Lines removed.
		public var removed: UInt32
		/// Files changed.
		public var files: UInt16
		/// Turn duration in seconds.
		public var durationS: UInt32
		/// Total tokens consumed.
		public var tokens: UInt64
		/// Estimated cost in US cents.
		public var cents: UInt32

		private enum CodingKeys: String, CodingKey {
			case added, removed, files
			case durationS = "duration_s"
			case tokens, cents
		}

		public init(from decoder: Decoder) throws {
			let container = try decoder.container(keyedBy: CodingKeys.self)
			added = try container.decodeIfPresent(UInt32.self, forKey: .added) ?? 0
			removed = try container.decodeIfPresent(UInt32.self, forKey: .removed) ?? 0
			files = try container.decodeIfPresent(UInt16.self, forKey: .files) ?? 0
			durationS = try container.decodeIfPresent(UInt32.self, forKey: .durationS) ?? 0
			tokens = try container.decodeIfPresent(UInt64.self, forKey: .tokens) ?? 0
			cents = try container.decodeIfPresent(UInt32.self, forKey: .cents) ?? 0
		}

		/// Whether any receipt metric is non-zero.
		public var hasMetrics: Bool {
			added > 0 || removed > 0 || files > 0 || durationS > 0 || tokens > 0 || cents > 0
		}
	}

	/// What the host calls itself. Views show the name the phone knows the
	/// host by instead, the key store's label (`PushKey.host`), as
	/// notifications do: it does not change with who produced the state.
	public var host: String
	/// The agent and what it works on, such as `omp · api`.
	public var label: String
	/// What the agent is doing or asking; may be empty.
	public var message: String
	/// Optional session title or headline (v2).
	public var title: String?
	/// Per-agent live status rows, up to 4 (v2).
	public var agents: [Agent]
	/// The approval or question the agent waits on, while there is one.
	/// Whether it can be answered from the Lock Screen is ``answerable(at:)``.
	public var ask: Ask?
	/// Finished-turn receipt metrics (v2).
	public var done: Done?
	/// `working`, `waiting`, `finished` or `failed`: the most urgent of the
	/// host's agents. Read it through ``phase``.
	public var state: String
	/// How many agents on the host are working.
	public var working: Int
	/// How many agents on the host wait for the user.
	public var waiting: Int
	/// When `state` began, in Unix seconds; the timer counts from it.
	public var since: Double
	/// When the host produced this state, in Unix seconds; a stale view
	/// counts "last seen" from it.
	public var at: Double?
	/// Increasing per grant: what decides which of two states is newer.
	public var seq: UInt64

	private enum CodingKeys: String, CodingKey {
		case v, host, label, message, title, agents, ask, done, state, working, waiting, since, at, seq
	}

	/// Decodes version 1 or 2 of the text; any other version is an error, and
	/// so is a text without the state. Missing optional strings default empty.
	public init(from decoder: Decoder) throws {
		let container = try decoder.container(keyedBy: CodingKeys.self)
		let version = try container.decode(Int.self, forKey: .v)
		guard version == 1 || version == 2 else {
			throw DecodingError.dataCorruptedError(
				forKey: .v, in: container, debugDescription: "unknown version \(version)")
		}
		host = try container.decode(String.self, forKey: .host)
		label = try container.decodeIfPresent(String.self, forKey: .label) ?? ""
		message = try container.decodeIfPresent(String.self, forKey: .message) ?? ""
		title = try container.decodeIfPresent(String.self, forKey: .title)
		agents = try container.decodeIfPresent([Agent].self, forKey: .agents) ?? []
		ask = try container.decodeIfPresent(Ask.self, forKey: .ask)
		done = try container.decodeIfPresent(Done.self, forKey: .done)
		state = try container.decode(String.self, forKey: .state)
		working = try container.decode(Int.self, forKey: .working)
		waiting = try container.decode(Int.self, forKey: .waiting)
		since = try container.decode(Double.self, forKey: .since)
		at = try container.decodeIfPresent(Double.self, forKey: .at)
		seq = try container.decode(UInt64.self, forKey: .seq)
	}

	/// ``state`` as a phase.
	public var phase: AidenActivityPhase {
		AidenActivityPhase(named: state)
	}

	/// The approval or question the buttons may answer at `now`: the ask of a
	/// state that is `waiting`, with a non-empty `id`, until `expires`.
	public func answerable(at now: Date) -> Ask? {
		guard state == AidenActivityPhase.waiting.rawValue,
			let ask,
			let id = ask.id, !id.isEmpty,
			let expires = ask.expires,
			Date(timeIntervalSince1970: expires) > now
		else {
			return nil
		}
		return ask
	}

	/// The text of a content state's `sealed`, which `key` must have sealed
	/// for `grant` under id `<grant>.activity` and kind `activity`; nil when
	/// it does not open or is not a version 1 or 2 text with its state.
	public static func open(sealed: String, grant: String, key: Data) -> AidenActivityText? {
		guard let plain = try? Sealed.open(sealed, key: key, grant: grant, id: "\(grant).activity", kind: "activity")
		else {
			return nil
		}
		return try? JSONDecoder().decode(AidenActivityText.self, from: plain)
	}

	/// What the app stored for `grant` (its key, and the label the phone
	/// knows the host by), for this process (the app or one of its
	/// extensions); nil when it has none.
	static func stored(grant: String) -> PushKey? {
		KeyStore.appIdentifier().flatMap { KeyStore.keys(app: $0)[grant] }
	}
}
