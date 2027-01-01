import SwiftUI
import WidgetKit

@main
struct GaugesWidget: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: GaugeAttributes.self) { context in
            GaugePair(context).frame(maxHeight: 110).padding(10)
        } dynamicIsland: { context in
            DynamicIsland {
                DynamicIslandExpandedRegion(.bottom) { GaugePair(context).frame(height: 90) }
            } compactLeading: {
                Image(systemName: "gauge.with.needle")
            } compactTrailing: {
                Text(first(context))
            } minimal: {
                Text(first(context))
            }
        }
        // CarPlay shows the small size.
        .supplementalActivityFamilies([.small])
    }

    private func first(_ context: ActivityViewContext<GaugeAttributes>) -> String {
        context.state.choice.left.text(context.isStale ? nil : context.state.left)
    }
}

private extension GaugePair {
    /// If the app stops sending, old numbers must not look like current ones.
    init(_ context: ActivityViewContext<GaugeAttributes>) {
        self.init(choice: context.state.choice,
                  left: context.isStale ? nil : context.state.left,
                  right: context.isStale ? nil : context.state.right)
    }
}
