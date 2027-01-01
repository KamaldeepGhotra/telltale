import SwiftUI
import WidgetKit

@main
struct GaugesWidget: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: GaugeAttributes.self) { context in
            GaugePair(context).frame(maxHeight: 110).padding(8)
        } dynamicIsland: { context in
            DynamicIsland {
                DynamicIslandExpandedRegion(.bottom) { GaugePair(context).frame(height: 90) }
            } compactLeading: {
                Image(systemName: "gauge.with.needle")
            } compactTrailing: {
                Text(coolant(context))
            } minimal: {
                Text(coolant(context))
            }
        }
        // CarPlay shows the small size.
        .supplementalActivityFamilies([.small])
    }

    private func coolant(_ context: ActivityViewContext<GaugeAttributes>) -> String {
        guard !context.isStale, let value = context.state.coolantC else { return "–" }
        return "\(Int(value))°"
    }
}

private extension GaugePair {
    /// If the app stops sending, old numbers must not look like current ones.
    init(_ context: ActivityViewContext<GaugeAttributes>) {
        self.init(coolantC: context.isStale ? nil : context.state.coolantC,
                  boostBar: context.isStale ? nil : context.state.boostBar)
    }
}
