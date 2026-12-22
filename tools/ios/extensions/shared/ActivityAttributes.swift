// Aiden's Live Activity type: one activity per paired host. Compiled into the
// app (through the bridge) and into the activity extension from this one
// file; the system matches the two by the unqualified type name, which a
// push-to-start payload's `attributes-type` names too.
//
// Needs ActivityState.swift.
import ActivityKit
import Foundation

/// The static attributes of a host's Live Activity. Nothing readable: the
/// host's name travels sealed inside the content state.
@available(iOS 17.2, *)
public struct AidenActivityAttributes: ActivityAttributes {
	/// What the host's agents are doing.
	public typealias ContentState = AidenActivityState

	/// The grant of the host this activity shows; it selects the key that
	/// opens the content state's text.
	public var grant: String

	/// The attributes of the activity of the host paired under `grant`.
	public init(grant: String) {
		self.grant = grant
	}
}
