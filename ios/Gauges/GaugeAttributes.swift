import ActivityKit

/// What the app sends to the gauges. Both sides compile this file.
struct GaugeAttributes: ActivityAttributes {
    /// `nil` means not known right now.
    struct ContentState: Codable, Hashable {
        var coolantC: Double?
        var boostBar: Double?
    }
}
