import Foundation
import Observation
import UIKit

/// Connects a link to the Rust recorder and publishes what the Live screen shows.
@MainActor @Observable
final class Drive {
    enum Ending {
        case saved
        /// Saved, but the connection broke, perhaps in the middle of the drive.
        case lost
        /// The engine never ran, so there is no trip.
        case engineOff
        case stoppedByHand
    }

    /// Both say whether the drive was started automatically.
    @ObservationIgnored var onRecording: (Bool) -> Void = { _ in }
    @ObservationIgnored var onEnd: (Ending, Bool) -> Void = { _, _ in }
    /// Every new set of live values, and the empty one at the end.
    @ObservationIgnored var onLive: (Live) -> Void = { _ in }
    /// Told once for each warning, while driving.
    @ObservationIgnored var onWarning: (Warning) -> Void = { _ in }
    private(set) var live = Drive.nothing(.ended)
    private(set) var problem: String?
    private(set) var active = false
    private(set) var stopping = false
    /// One sentence about the drive that just ended.
    private(set) var verdict: String?

    @ObservationIgnored private var link: AdapterLink?
    @ObservationIgnored private var recorder: Recorder?
    /// The newest trip before this drive.
    @ObservationIgnored private var lastTrip: Int64?
    @ObservationIgnored private var automatic = false
    @ObservationIgnored private var background = UIBackgroundTaskIdentifier.invalid
    private let database: String

    init(database: String = Database.path) {
        self.database = database
    }

    func start(over link: AdapterLink, automatic: Bool = false) {
        guard !active else { return }
        self.automatic = automatic
        active = true
        stopping = false
        problem = nil
        // An automatic try may find a parked car. The last drive is then still the news.
        if !automatic { verdict = nil }
        live = Drive.nothing(.connecting)
        self.link = link
        if automatic {
            // Time for the first questions and for saving. In between, each reply keeps the app awake.
            background = UIApplication.shared.beginBackgroundTask { [weak self] in
                MainActor.assumeIsolated { self?.endBackgroundTask() }
            }
        } else {
            // Keeps the live numbers visible. The drive itself goes on if the phone is locked.
            UIApplication.shared.isIdleTimerDisabled = true
        }

        link.onReady = { [weak self] in MainActor.assumeIsolated { self?.record() } }
        link.onBytes = { [weak self] bytes in MainActor.assumeIsolated { self?.recorder?.feed(bytes: bytes) } }
        link.onLost = { [weak self] reason in MainActor.assumeIsolated { self?.lost(reason) } }
        link.open()
    }

    /// Ends the drive and saves it.
    func stop() {
        stopping = true
        if let recorder { recorder.stop() } else { finish() }
    }

    private static func nothing(_ state: DriveState) -> Live {
        Live(state: state, speedKmh: nil, rpm: nil, coolantC: nil, voltage: nil, longTrimPct: nil, boostBar: nil, problem: nil)
    }

    private func record() {
        guard active, recorder == nil else { return }
        lastTrip = try? History.open(database: database).trips().first?.id
        let recorder = Recorder.start(database: database)
        self.recorder = recorder
        // nextOutgoing waits, so it needs a thread of its own.
        Thread.detachNewThread { [weak self] in
            while let bytes = recorder.nextOutgoing() {
                DispatchQueue.main.async { MainActor.assumeIsolated { self?.link?.send(bytes) } }
            }
        }
        Task { [weak self] in
            var told = false
            while let self, self.recorder === recorder {
                let warned = self.live.warnings.count
                self.live = recorder.live()
                self.live.warnings.dropFirst(warned).forEach(self.onWarning)
                self.onLive(self.live)
                if self.live.state == .running, !told {
                    told = true
                    self.onRecording(self.automatic)
                }
                if self.live.state == .ended { return self.finish() }
                try? await Task.sleep(for: .milliseconds(250))
            }
        }
    }

    private func lost(_ reason: String) {
        problem = reason
        // The recorder still has to save the trip. The loop in record() then finishes.
        if let recorder { recorder.disconnected() } else { finish() }
    }

    /// Nothing if the engine never ran, because then there is no new trip.
    private func judge() throws -> String? {
        let history = try History.open(database: database)
        guard let trip = try history.trips().first, trip.id != lastTrip else { return nil }
        let serious = try history.checkTrip(trip: trip.id).filter { $0.level == .act || $0.level == .watch }
        guard let first = serious.first else { return "Last drive: nothing unusual in what was recorded." }
        let more = serious.count > 1 ? " and \(serious.count - 1) more" : ""
        return "Last drive: \(first.title)\(more). See Trips."
    }

    private func finish() {
        problem = problem ?? live.problem
        let trip = try? History.open(database: database).trips().first?.id
        let saved = recorder != nil && trip != nil && trip != lastTrip
        let ending: Ending = stopping ? .stoppedByHand : !saved ? .engineOff : problem != nil ? .lost : .saved
        if saved { verdict = try? judge() }
        // A parked car that does not answer is no problem if nobody asked.
        if automatic, !saved { problem = nil }
        // Old numbers on screen would look like current ones.
        live = Drive.nothing(.ended)
        onLive(live)
        link?.close()
        link = nil
        recorder = nil
        active = false
        stopping = false
        UIApplication.shared.isIdleTimerDisabled = false
        onEnd(ending, automatic)
        endBackgroundTask()
    }

    private func endBackgroundTask() {
        guard background != .invalid else { return }
        UIApplication.shared.endBackgroundTask(background)
        background = .invalid
    }
}
