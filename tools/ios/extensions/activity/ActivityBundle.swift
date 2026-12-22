// The WidgetKit extension AidenActivity.appex: Aiden's Live Activity on the
// Lock Screen and in the Dynamic Island. Its executable's entry point is
// Foundation's `NSExtensionMain` (linked with `-e _NSExtensionMain`), and
// WidgetKit finds the bundle below by its `@main`.
import ActivityKit
import SwiftUI
import WidgetKit

/// The extension's widgets: the one Live Activity.
@main
struct AidenActivityBundle: WidgetBundle {
	var body: some Widget {
		AidenLiveActivity()
	}
}

extension ActivityScene {
	/// The scene of an activity as the system hands it to a view, its text
	/// opened with what the app stored for the activity's grant.
	init(_ context: ActivityViewContext<AidenActivityAttributes>) {
		let grant = context.attributes.grant
		self.init(state: context.state, grant: grant, isStale: context.isStale, key: AidenActivityText.stored(grant: grant))
	}
}

/// What a host's agents are doing, for `AidenActivityAttributes`.
struct AidenLiveActivity: Widget {
	var body: some WidgetConfiguration {
		ActivityConfiguration(for: AidenActivityAttributes.self) { context in
			LockScreenView(scene: ActivityScene(context))
		} dynamicIsland: { context in
			let scene = ActivityScene(context)
			return DynamicIsland {
				DynamicIslandExpandedRegion(.leading) {
					IslandExpandedLeading(scene: scene)
				}
				DynamicIslandExpandedRegion(.trailing) {
					IslandExpandedTrailing(scene: scene)
				}
				DynamicIslandExpandedRegion(.bottom) {
					IslandExpandedBottom(scene: scene)
				}
			} compactLeading: {
				IslandCompactLeading(scene: scene)
			} compactTrailing: {
				IslandCompactTrailing(scene: scene)
			} minimal: {
				IslandMinimal(scene: scene)
			}
			.keylineTint(scene.isStale ? .gray : AidenPalette(.dark).tone(scene.phase))
		}
	}
}
