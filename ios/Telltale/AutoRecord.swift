import Foundation
import Observation
import UserNotifications

/// Starts recording by itself when the adapter comes within reach. The system does the waiting, so the
/// app can sleep or be closed by iOS. Swiping the app away ends the waiting until it is opened again.
@MainActor @Observable
final class AutoRecord {
    /// Where the Bluetooth link saves the identifier that this phone gave the adapter.
    nonisolated static let adapterKey = "adapter"
    private static let enabledKey = "recordAutomatically"

    private(set) var enabled: Bool
    private(set) var waiting = false
    private(set) var problem: String?

    @ObservationIgnored private let drive: Drive
    @ObservationIgnored private let defaults: UserDefaults
    @ObservationIgnored private let makeLink: (UUID, TimeInterval) -> AdapterLink
    @ObservationIgnored private let notify: (String, String) -> Void
    @ObservationIgnored private var link: AdapterLink?
    @ObservationIgnored private var scanning = false

    init(drive: Drive, defaults: UserDefaults = .standard,
         notify: @escaping (String, String) -> Void = AutoRecord.show,
         makeLink: @escaping (UUID, TimeInterval) -> AdapterLink) {
        self.drive = drive
        self.defaults = defaults
        self.notify = notify
        self.makeLink = makeLink
        enabled = defaults.bool(forKey: Self.enabledKey)
        drive.onRecording = { [weak self] automatic in
            if automatic { self?.notify("Recording this drive", "Telltale started by itself.") }
        }
        drive.onEnd = { [weak self] ending, automatic in self?.ended(ending, automatic) }
        wait(after: 0)
    }

    var knowsAdapter: Bool { defaults.string(forKey: Self.adapterKey) != nil }

    func set(_ on: Bool) {
        enabled = on
        defaults.set(on, forKey: Self.enabledKey)
        problem = nil
        pace = Pace()
        if on { wait(after: 0) } else { giveUp() }
    }

    /// The user may be about to drive, so a long pause ends here. A drive stopped by hand stays stopped.
    func appOpened() {
        guard !pace.stoppedByHand(now: .now), !scanning else { return }
        giveUp()
        pace = Pace()
        wait(after: 0)
    }

    /// The adapter takes one connection at a time.
    func scanChanged(active: Bool) {
        scanning = active
        if active { giveUp() } else { wait(after: Pace.short) }
    }

    /// Called when the user connects by hand.
    func driveChanged(active: Bool) {
        if active { giveUp() }
    }

    private var pace: Pace {
        get { defaults.data(forKey: "pace").flatMap { try? JSONDecoder().decode(Pace.self, from: $0) } ?? Pace() }
        set { defaults.set(try? JSONEncoder().encode(newValue), forKey: "pace") }
    }

    private func wait(after delay: TimeInterval) {
        guard enabled, !drive.active, !scanning, link == nil,
              let id = defaults.string(forKey: Self.adapterKey).flatMap(UUID.init) else { return }
        let link = makeLink(id, delay)
        self.link = link
        waiting = true
        problem = nil
        link.onReady = { [weak self] in MainActor.assumeIsolated { self?.begin() } }
        link.onLost = { [weak self] reason in
            MainActor.assumeIsolated {
                self?.giveUp()
                self?.problem = reason
            }
        }
        link.open()
    }

    private func giveUp() {
        link?.close()
        link = nil
        waiting = false
    }

    private func begin() {
        guard let link, !drive.active else { return giveUp() }
        self.link = nil
        waiting = false
        drive.start(over: link, automatic: true)
    }

    private func ended(_ ending: Drive.Ending, _ automatic: Bool) {
        if automatic, ending == .saved || ending == .lost { notify("Drive saved", drive.verdict ?? "See Trips.") }
        var pace = pace
        let delay = pace.next(after: ending, now: .now)
        self.pace = pace
        wait(after: delay)
    }

    nonisolated static func show(_ title: String, _ body: String) {
        let content = UNMutableNotificationContent()
        content.title = title
        content.body = body
        UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: "drive", content: content, trigger: nil))
    }
}

/// How long to leave the adapter alone. It falls asleep only after 20 to 30 minutes without a
/// connection, so asking a parked car every minute all night would keep the adapter awake.
struct Pace: Codable, Equatable {
    static let short: TimeInterval = 60
    static let long: TimeInterval = 35 * 60
    private static let quickFor: TimeInterval = 15 * 60
    /// A later connection than this means that the phone was away or the adapter slept.
    private static let onTime: TimeInterval = 5 * 60

    private var idleSince: Date?
    private var nextTry: Date?
    private var byHand = false

    mutating func next(after ending: Drive.Ending, now: Date) -> TimeInterval {
        let away = nextTry.map { now > $0 + Self.onTime } ?? true
        if ending != .engineOff || away || idleSince == nil { idleSince = now }
        byHand = ending == .stoppedByHand
        let delay: TimeInterval = switch ending {
        case .lost: 5
        case .saved: Self.short
        case .engineOff: now.timeIntervalSince(idleSince!) < Self.quickFor ? Self.short : Self.long
        case .stoppedByHand: Self.long
        }
        nextTry = now + delay
        return delay
    }

    func stoppedByHand(now: Date) -> Bool { byHand && nextTry.map { now < $0 } ?? false }
}
