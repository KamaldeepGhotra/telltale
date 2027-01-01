import ActivityKit
import UIKit

/// Shows the drive as gauges on the lock screen and in CarPlay (a Live Activity).
@MainActor
final class DriveGauges {
    private static let updateEvery: TimeInterval = 2
    private static let staleAfter: TimeInterval = 30

    private var activity: Activity<GaugeAttributes>?
    private var updated = Date.distantPast

    init() {
        // Left over if the app was closed during a drive.
        Self.end(Activity<GaugeAttributes>.activities)
    }

    func show(_ live: Live) {
        switch live.state {
        case .running, .paused: update(live)
        case .ended:
            if let activity { Self.end([activity]) }
            activity = nil
            updated = .distantPast
        case .connecting, .waitingForEngine: break
        }
    }

    private func update(_ live: Live) {
        guard Date.now.timeIntervalSince(updated) >= Self.updateEvery else { return }
        updated = .now
        // With the engine stopped, the recorder asks only for the engine speed, so the last boost is old.
        let state = GaugeAttributes.ContentState(coolantC: live.coolantC, boostBar: live.state == .running ? live.boostBar : nil)
        let content = ActivityContent(state: state, staleDate: .now + Self.staleAfter)
        if let activity {
            Task { await activity.update(content) }
        } else if UIApplication.shared.applicationState == .active {
            // iOS lets an app start this only while it is on screen. A drive that began in the
            // background gets its gauges when the app is opened.
            activity = try? Activity.request(attributes: GaugeAttributes(), content: content)
        }
    }

    /// Ending takes a moment, and the app may be about to be suspended.
    private static func end(_ activities: [Activity<GaugeAttributes>]) {
        guard !activities.isEmpty else { return }
        let task = UIApplication.shared.beginBackgroundTask()
        Task {
            for activity in activities { await activity.end(nil, dismissalPolicy: .immediate) }
            UIApplication.shared.endBackgroundTask(task)
        }
    }
}
