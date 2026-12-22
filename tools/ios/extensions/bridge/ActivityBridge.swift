// The C surface of Aiden's Live Activity, for the Rust app: a static library
// (`libAidenActivityBridge.a`) compiled for the app's own deployment target
// (iOS 16.0) whose ActivityKit use sits behind `@available(iOS 17.2, *)`,
// which keeps ActivityKit weak-linked.
//
// The declarations, as C (Rust declares them by hand). Strings are
// NUL-terminated UTF-8, read before the call returns; every function may be
// called from any thread; handlers are called on the main thread with
// strings valid for the call.
//
//   // Whether this system has Live Activities (iOS 17.2 or later) and the
//   // user has them turned on for the app.
//   bool aiden_activity_supported(void);
//
//   // Shows `state_json` (the contract's content state) in the activity of
//   // `grant`: updates the running one, else starts one, which the system
//   // allows only while the app is in the foreground or just leaving it.
//   // `alert` lights the screen and expands the island for an update; a
//   // start shows itself. `stale_s` is how long until the view calls itself
//   // stale, 0 for never. Only a state whose sealed text opens with the
//   // key the app stored for `grant` is shown, and what orders states is the
//   // `seq` inside that text: one below the sealed `seq` of the state shown
//   // is dropped. Returns
//   //   0  started, or the update is queued behind that activity's earlier
//   //      ones (an update never waits for the system; a start does),
//   //   1  unsupported: below iOS 17.2, or the app is not built for
//   //      activities,
//   //   2  the user turned Live Activities off,
//   //   3  the app is not in the foreground, so none can start,
//   //   4  `state_json` is not a content state, is too large, or its text
//   //      does not open (no key for the grant, or not what the host sealed),
//   //   5  the system refused for another reason (logged).
//   int32_t aiden_activity_start_or_update(const char *grant, const char *state_json,
//                                         bool alert, uint32_t stale_s);
//
//   // Ends the activities of `grant`, leaving `state_json` as the final
//   // state (NULL, or a state whose text does not open: the state shown) on
//   // the Lock Screen for `dismiss_s` seconds (0: gone at once; the system
//   // caps it at four hours).
//   void aiden_activity_end(const char *grant, const char *state_json, uint32_t dismiss_s);
//
//   // Installs the receiver of push tokens, lowercase hex:
//   //   handler(NULL, token)   the device's push-to-start token,
//   //   handler(NULL, NULL)    the user turned Live Activities off,
//   //   handler(grant, token)  the update token of the activity of `grant`,
//   //   handler(grant, NULL)   that activity ended or was dismissed.
//   // It is told the tokens known when it is installed, then those of
//   // activities started later by the app or by a push, and each
//   // replacement.
//   void aiden_activity_set_token_handler(void (*handler)(const char *grant, const char *token));
//
//   // Installs the receiver of the activity's Allow and Deny buttons:
//   // `answer` is `allow-once`, `allow-session` or `deny`. The system
//   // launches the app in the background to deliver one, so install it at
//   // launch, before the run loop turns.
//   void aiden_activity_set_answer_handler(void (*handler)(const char *grant, const char *ask,
//                                                         const char *answer));
import ActivityKit
import Foundation
import os

private let log = Logger(subsystem: Bundle.main.bundleIdentifier ?? "ca.rbc.aidenstudio", category: "live-activity")

private typealias TokenHandler = @convention(c) (UnsafePointer<CChar>?, UnsafePointer<CChar>?) -> Void

/// `aiden_activity_start_or_update`'s results.
private enum Outcome: Int32 {
	case shown = 0
	case unsupported = 1
	case disabled = 2
	case notForeground = 3
	case badState = 4
	case refused = 5
}

@available(iOS 17.2, *)
private final class Activities: Sendable {
	static let shared = Activities()

	/// An activity that has not ended.
	private struct Tracked {
		let activity: Activity<AidenActivityAttributes>
		let grant: String
		/// Its latest update token.
		var token: Data?
	}

	private struct State {
		var handler: TokenHandler?
		/// The device's latest push-to-start token.
		var startToken: Data?
		/// The activities that have not ended, by id. Updates find theirs
		/// here rather than in the system's list, which is a round trip to
		/// the system on the caller's thread.
		var tracked: [String: Tracked] = [:]
		/// The ids of the activities asked to end, which the system lists as
		/// running for a moment longer.
		var ending: Set<String> = []
	}

	private let state = OSAllocatedUnfairLock(initialState: State())
	/// Updates and ends, applied one at a time in the order they were asked.
	private let jobs: AsyncStream<@Sendable () async -> Void>.Continuation

	private init() {
		let (stream, jobs) = AsyncStream.makeStream(of: (@Sendable () async -> Void).self)
		self.jobs = jobs
		Task {
			for await job in stream {
				await job()
			}
		}
		Task {
			for await token in Activity<AidenActivityAttributes>.pushToStartTokenUpdates {
				let changed = self.state.withLock { state in
					defer { state.startToken = token }
					return state.startToken != token
				}
				if changed {
					self.tell(grant: nil, token: token)
				}
			}
		}
		Task {
			for await enabled in ActivityAuthorizationInfo().activityEnablementUpdates where !enabled {
				self.state.withLock { $0.startToken = nil }
				self.tell(grant: nil, token: nil)
			}
		}
		Task {
			self.trackListed()
			for await activity in Activity<AidenActivityAttributes>.activityUpdates {
				self.track(activity)
			}
		}
	}

	/// A content state the host of `grant` sealed: `json` decoded, with what
	/// its text says and the key that opened it. Nil for anything else; the
	/// clear members beside the seal prove nothing.
	private static func authentic(_ json: String, grant: String) -> (state: AidenActivityState, text: AidenActivityText, key: Data)? {
		guard let state = try? JSONDecoder().decode(AidenActivityState.self, from: Data(json.utf8)),
			let key = AidenActivityText.stored(grant: grant)?.key,
			let text = AidenActivityText.open(sealed: state.sealed, grant: grant, key: key)
		else {
			return nil
		}
		return (state, text, key)
	}

	/// Tracks the activities the system lists: those started before this
	/// launch or by a push.
	private func trackListed() {
		for activity in Activity<AidenActivityAttributes>.activities {
			track(activity)
		}
	}

	/// Remembers `activity` until it ends and reports its update tokens,
	/// then its end, to the token handler.
	private func track(_ activity: Activity<AidenActivityAttributes>) {
		guard activity.activityState != .ended, activity.activityState != .dismissed else {
			return
		}
		let grant = activity.attributes.grant
		let isNew = state.withLock { state in
			guard state.tracked[activity.id] == nil, !state.ending.contains(activity.id) else {
				return false
			}
			state.tracked[activity.id] = Tracked(activity: activity, grant: grant)
			return true
		}
		guard isNew else {
			return
		}
		let tokens = Task {
			for await token in activity.pushTokenUpdates {
				let changed = self.state.withLock { state in
					guard let known = state.tracked[activity.id], known.token != token else {
						return false
					}
					state.tracked[activity.id]?.token = token
					return true
				}
				if changed {
					self.tell(grant: grant, token: token)
				}
			}
		}
		Task {
			for await phase in activity.activityStateUpdates where phase == .ended || phase == .dismissed {
				break
			}
			tokens.cancel()
			self.state.withLock { state in
				state.tracked[activity.id] = nil
				state.ending.remove(activity.id)
			}
			self.tell(grant: grant, token: nil)
		}
	}

	private func running(grant: String) -> Activity<AidenActivityAttributes>? {
		state.withLock { state in
			state.tracked.first { $0.value.grant == grant && !state.ending.contains($0.key) }?.value.activity
		}
	}

	func startOrUpdate(grant: String, json: String, alert: Bool, staleAfter: UInt32) -> Outcome {
		guard let (next, text, key) = Self.authentic(json, grant: grant) else {
			return .badState
		}
		let content = ActivityContent(
			state: next,
			staleDate: staleAfter > 0 ? Date(timeIntervalSinceNow: TimeInterval(staleAfter)) : nil,
			relevanceScore: text.phase == .waiting ? 100 : 50)
		var running = running(grant: grant)
		if running == nil {
			trackListed()
			running = self.running(grant: grant)
		}
		if let running {
			let alertText: String = {
				if let askText = text.ask?.text, !askText.isEmpty {
					return askText
				}
				if !text.message.isEmpty {
					return text.message
				}
				return text.phase.fallback
			}()
			let body = LocalizedStringResource(String.LocalizationValue(alertText))
			jobs.yield {
				// A state shown that does not open (a push the host did not
				// seal) has no place in the order: anything of the host's
				// replaces it.
				let shown = AidenActivityText.open(sealed: running.content.state.sealed, grant: grant, key: key)
				if let shown, text.seq < shown.seq {
					return
				}
				await running.update(
					content,
					alertConfiguration: alert ? AlertConfiguration(title: "Aiden", body: body, sound: .default) : nil)
			}
			return .shown
		}
		guard ActivityAuthorizationInfo().areActivitiesEnabled else {
			return .disabled
		}
		do {
			track(
				try Activity.request(
					attributes: AidenActivityAttributes(grant: grant), content: content, pushType: .token))
			return .shown
		} catch let error as ActivityAuthorizationError {
			switch error {
			case .denied:
				return .disabled
			case .visibility:
				return .notForeground
			case .unsupported, .unsupportedTarget:
				return .unsupported
			case .attributesTooLarge:
				return .badState
			default:
				log.error("starting the activity: \(String(describing: error), privacy: .public)")
				return .refused
			}
		} catch {
			log.error("starting the activity: \(String(describing: error), privacy: .public)")
			return .refused
		}
	}

	func end(grant: String, json: String?, dismissAfter: UInt32) {
		let last = json.flatMap { Self.authentic($0, grant: grant) }.map { ActivityContent(state: $0.state, staleDate: nil) }
		let policy: ActivityUIDismissalPolicy =
			dismissAfter == 0 ? .immediate : .after(Date(timeIntervalSinceNow: TimeInterval(dismissAfter)))
		state.withLock { state in
			for (id, tracked) in state.tracked where tracked.grant == grant {
				state.ending.insert(id)
			}
		}
		jobs.yield {
			for activity in Activity<AidenActivityAttributes>.activities where activity.attributes.grant == grant {
				await activity.end(last, dismissalPolicy: policy)
			}
		}
	}

	func setTokenHandler(_ handler: TokenHandler) {
		let (start, updates) = state.withLock { state in
			state.handler = handler
			let updates = state.tracked.values.compactMap { tracked in tracked.token.map { (tracked.grant, $0) } }
			return (state.startToken, updates)
		}
		if let start {
			tell(grant: nil, token: start)
		}
		for (grant, token) in updates {
			tell(grant: grant, token: token)
		}
	}

	private func tell(grant: String?, token: Data?) {
		let hex = token.map { $0.map { String(format: "%02x", $0) }.joined() }
		DispatchQueue.main.async {
			guard let handler = self.state.withLock({ $0.handler }) else {
				return
			}
			withOptionalCString(grant) { grant in
				withOptionalCString(hex) { hex in
					handler(grant, hex)
				}
			}
		}
	}
}

private func withOptionalCString(_ text: String?, _ body: (UnsafePointer<CChar>?) -> Void) {
	guard let text else {
		return body(nil)
	}
	text.withCString(body)
}

/// `bool aiden_activity_supported(void)`.
@_cdecl("aiden_activity_supported")
public func aiden_activity_supported() -> Bool {
	guard #available(iOS 17.2, *) else {
		return false
	}
	return ActivityAuthorizationInfo().areActivitiesEnabled
}

/// `int32_t aiden_activity_start_or_update(const char *grant, const char *state_json, bool alert, uint32_t stale_s)`.
@_cdecl("aiden_activity_start_or_update")
public func aiden_activity_start_or_update(
	_ grant: UnsafePointer<CChar>, _ stateJSON: UnsafePointer<CChar>, _ alert: Bool, _ staleSeconds: UInt32
) -> Int32 {
	guard #available(iOS 17.2, *) else {
		return Outcome.unsupported.rawValue
	}
	return Activities.shared.startOrUpdate(
		grant: String(cString: grant), json: String(cString: stateJSON), alert: alert, staleAfter: staleSeconds
	).rawValue
}

/// `void aiden_activity_end(const char *grant, const char *state_json, uint32_t dismiss_s)`.
@_cdecl("aiden_activity_end")
public func aiden_activity_end(
	_ grant: UnsafePointer<CChar>, _ stateJSON: UnsafePointer<CChar>?, _ dismissSeconds: UInt32
) {
	guard #available(iOS 17.2, *) else {
		return
	}
	Activities.shared.end(
		grant: String(cString: grant), json: stateJSON.map { String(cString: $0) }, dismissAfter: dismissSeconds)
}

/// `void aiden_activity_set_token_handler(void (*handler)(const char *grant, const char *token))`.
@_cdecl("aiden_activity_set_token_handler")
public func aiden_activity_set_token_handler(
	_ handler: @escaping @convention(c) (UnsafePointer<CChar>?, UnsafePointer<CChar>?) -> Void
) {
	guard #available(iOS 17.2, *) else {
		return
	}
	Activities.shared.setTokenHandler(handler)
}

/// `void aiden_activity_set_answer_handler(void (*handler)(const char *grant, const char *ask, const char *answer))`.
@_cdecl("aiden_activity_set_answer_handler")
public func aiden_activity_set_answer_handler(_ handler: @escaping AidenAnswerHook.Handler) {
	AidenAnswerHook.install(handler)
}
