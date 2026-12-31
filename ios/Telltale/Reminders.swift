import Foundation
import UserNotifications

/// Notifications for services, planned on this phone. Nothing is sent anywhere.
enum Reminders {
    static let key = "remindOfServices"
    private static let ahead: Double = 30 * 86_400

    /// Asks for permission the first time. Returns whether notifications are allowed.
    static func ask() async -> Bool {
        (try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound])) ?? false
    }

    /// Plans everything again, because each drive and each entry can move the dates.
    static func update() async {
        let center = UNUserNotificationCenter.current()
        guard UserDefaults.standard.bool(forKey: key) else { return center.removeAllPendingNotificationRequests() }
        let now = Date.now
        // If the data cannot be read, keep what is planned.
        guard let list = try? History.open(database: Database.path).maintenance(now: now.timeIntervalSince1970) else { return }
        center.removeAllPendingNotificationRequests()
        var told = UserDefaults.standard.dictionary(forKey: "toldAbout") as? [String: Double] ?? [:]
        for service in list.services {
            guard let plan = plan(service, now: now, told: told[service.item]) else { continue }
            let content = UNMutableNotificationContent()
            content.title = service.item
            content.body = service.due == .overdue ? "This service is overdue." : "This service is due soon."
            content.sound = .default
            let parts = Calendar.current.dateComponents([.year, .month, .day, .hour], from: plan.date)
            let trigger = UNCalendarNotificationTrigger(dateMatching: parts, repeats: false)
            do {
                try await center.add(UNNotificationRequest(identifier: service.item, content: content, trigger: trigger))
                if plan.immediate { told[service.item] = plan.date.timeIntervalSince1970 }
            } catch {
                continue
            }
        }
        UserDefaults.standard.set(told, forKey: "toldAbout")
    }

    /// When to remind, at 10 in the morning. Nothing if there is no date, or if a reminder for this
    /// round of the service already appeared.
    static func plan(_ service: Service, now: Date, told: Double?) -> (date: Date, immediate: Bool)? {
        guard service.due != .unknown, let last = service.lastTs else { return nil }
        let tomorrow = morning(after: now)
        let dueNow = service.due == .overdue || service.due == .soon
        if !dueNow {
            guard let expected = service.expectedTs else { return nil }
            let date = morning(after: Date(timeIntervalSince1970: expected - ahead))
            if date > tomorrow { return (date, false) }
        }
        if let told, told > last {
            // Planned for tomorrow by an earlier call, and removed with the others. Plan it again.
            let planned = Date(timeIntervalSince1970: told)
            return planned > now ? (planned, true) : nil
        }
        return (tomorrow, true)
    }

    private static func morning(after date: Date) -> Date {
        Calendar.current.nextDate(after: date, matching: DateComponents(hour: 10), matchingPolicy: .nextTime) ?? date
    }
}
