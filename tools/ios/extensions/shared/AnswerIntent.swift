// The Live Activity's Allow and Deny buttons. Compiled into the app (through
// the bridge) and into the activity extension; the system performs an intent
// in the app's process when the app bundle carries the App Intents metadata,
// launching the app in the background when it is not running.
import AppIntents
import Foundation
import os

/// Where an answer goes when its intent performs: the C callback the app
/// installed. Nothing is installed in the extension's process, and an answer
/// performed there goes nowhere.
public enum AidenAnswerHook {
	/// The app's callback: grant, ask id and answer as NUL-terminated UTF-8,
	/// valid for the call.
	public typealias Handler = @convention(c) (UnsafePointer<CChar>, UnsafePointer<CChar>, UnsafePointer<CChar>) -> Void

	private static let installed = OSAllocatedUnfairLock<Handler?>(initialState: nil)

	/// Installs the callback of this process, or removes it with nil.
	public static func install(_ handler: Handler?) {
		installed.withLock { $0 = handler }
	}

	/// Calls the installed callback on the main thread and returns once it
	/// has returned.
	@MainActor
	static func deliver(grant: String, ask: String, answer: String) {
		guard let handler = installed.withLock({ $0 }) else {
			return
		}
		grant.withCString { grant in
			ask.withCString { ask in
				answer.withCString { answer in
					handler(grant, ask, answer)
				}
			}
		}
	}
}

/// Answers the approval `ask` of the host paired under `grant` with
/// `allow-once`, `allow-session` or `deny`. The device must be unlocked: the
/// system asks for it before performing.
@available(iOS 17.2, *)
public struct AidenAnswerIntent: LiveActivityIntent {
	/// The intent's name where the system shows one.
	public static let title: LocalizedStringResource = "Answer an agent"
	/// What the intent does, in the system's words for it.
	public static let description = IntentDescription("Answers the approval an agent waits on.")
	/// Kept out of Shortcuts and Spotlight: it only means something on the
	/// activity.
	public static let isDiscoverable = false
	/// The system unlocks the device before performing.
	public static let authenticationPolicy = IntentAuthenticationPolicy.requiresAuthentication

	/// The grant of the host that asked.
	@Parameter(title: "Grant")
	public var grant: String
	/// The host's id of the approval.
	@Parameter(title: "Ask")
	public var ask: String
	/// `allow-once`, `allow-session` or `deny`.
	@Parameter(title: "Answer")
	public var answer: String

	/// An intent the system fills in.
	public init() {
		grant = ""
		ask = ""
		answer = ""
	}

	/// The answer `answer` to `ask`.
	public init(grant: String, ask: String, answer: String) {
		self.grant = grant
		self.ask = ask
		self.answer = answer
	}

	/// Hands the answer to the app's callback.
	public func perform() async throws -> some IntentResult {
		await AidenAnswerHook.deliver(grant: grant, ask: ask, answer: answer)
		return .result()
	}
}

/// Denies the approval `ask` of the host paired under `grant`. It performs on
/// a locked device, and deny is all it can answer.
@available(iOS 17.2, *)
public struct AidenDenyIntent: LiveActivityIntent {
	/// The intent's name where the system shows one.
	public static let title: LocalizedStringResource = "Deny an agent"
	/// What the intent does, in the system's words for it.
	public static let description = IntentDescription("Denies the approval an agent waits on.")
	/// Kept out of Shortcuts and Spotlight: it only means something on the
	/// activity.
	public static let isDiscoverable = false
	/// Performs on a locked device.
	public static let authenticationPolicy = IntentAuthenticationPolicy.alwaysAllowed

	/// The grant of the host that asked.
	@Parameter(title: "Grant")
	public var grant: String
	/// The host's id of the approval.
	@Parameter(title: "Ask")
	public var ask: String

	/// An intent the system fills in.
	public init() {
		grant = ""
		ask = ""
	}

	/// The denial of `ask`.
	public init(grant: String, ask: String) {
		self.grant = grant
		self.ask = ask
	}

	/// Hands `deny` to the app's callback.
	public func perform() async throws -> some IntentResult {
		await AidenAnswerHook.deliver(grant: grant, ask: ask, answer: "deny")
		return .result()
	}
}
