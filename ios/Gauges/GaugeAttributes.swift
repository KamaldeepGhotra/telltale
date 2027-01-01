import ActivityKit

/// What the app sends to the gauges. Both sides compile this file.
struct GaugeAttributes: ActivityAttributes {
    struct ContentState: Codable, Hashable {
        var choice: GaugeChoice
        /// `nil` means not known right now.
        var left: Double?
        var right: Double?
    }
}
