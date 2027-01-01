import UserNotifications

extension Warning {
    var title: String {
        switch self {
        case .tooHot: "The engine is too hot"
        case .newCode(let code): "New fault: \(CodeText.title(code))"
        }
    }

    var advice: String {
        switch self {
        case .tooHot(let coolantC): "Coolant is at \(Int(coolantC)) °C. Stop when it is safe, switch the engine off and let it cool."
        case .newCode(let code): "The car reported \(code) on this drive. If the check-engine light flashes, stop when it is safe. Otherwise scan the car after the drive."
        }
    }

    func notify() {
        let content = UNMutableNotificationContent()
        content.title = title
        content.body = advice
        content.sound = .default
        UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: title, content: content, trigger: nil))
    }
}
