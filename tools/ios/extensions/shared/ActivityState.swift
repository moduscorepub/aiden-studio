// A Live Activity's content state as it travels: the one shape of the app's
// local updates, of APNs `content-state` and of FCM data.
import Foundation

/// What a host's agents are doing. The system decodes pushes with a default
/// `JSONDecoder`, so times are Unix seconds as numbers and the keys are the
/// properties' names.
///
/// Only `sealed` is authenticated: it carries the same state inside the
/// host's seal, and whoever opens it shows what it says. The members beside
/// it are in the clear, where the push gateway could change them; they serve
/// a view that has no key for the grant, for its fallback sentence and
/// nothing else.
public struct AidenActivityState: Codable, Hashable, Sendable {
	/// `working`, `waiting`, `finished` or `failed`: the most urgent of the
	/// host's agents. Read it through ``phase``.
	public var state: String
	/// How many agents on the host are working.
	public var working: Int
	/// How many agents on the host wait for the user.
	public var waiting: Int
	/// When `state` began, in Unix seconds.
	public var since: Double
	/// The host's counter for this state. Order comes from the sealed one.
	public var seq: UInt64
	/// The text and the state (`AidenActivityText`), sealed with the grant's
	/// key under `id` = `<grant>.activity`, `kind` = `activity`.
	public var sealed: String
	/// When the host produced this state, in Unix seconds. Absent from hosts
	/// that do not send it.
	public var at: Double?

	/// A content state from its parts.
	public init(
		state: String, working: Int, waiting: Int, since: Double, seq: UInt64, sealed: String,
		at: Double? = nil
	) {
		self.state = state
		self.working = working
		self.waiting = waiting
		self.since = since
		self.seq = seq
		self.sealed = sealed
		self.at = at
	}

	/// The clear ``state`` as a phase.
	public var phase: AidenActivityPhase {
		AidenActivityPhase(named: state)
	}
}

/// What a host's most urgent agent is doing.
public enum AidenActivityPhase: String, Sendable {
	/// Agents are under way.
	case working
	/// An agent waits for the user.
	case waiting
	/// The last agent finished its turn.
	case finished
	/// An agent stopped with an error.
	case failed

	/// The phase a state's `state` names; a name this build does not know
	/// reads as working.
	public init(named state: String) {
		self = AidenActivityPhase(rawValue: state) ?? .working
	}

	/// The text shown where the sealed one cannot be: the body of the alert
	/// that accompanies an update, as the push gateway words it.
	public var fallback: String {
		switch self {
		case .working: "An agent is working"
		case .waiting: "An agent needs you"
		case .finished: "An agent finished"
		case .failed: "An agent stopped with an error"
		}
	}
}
