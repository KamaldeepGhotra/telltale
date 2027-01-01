import Foundation

/// English for trouble codes. A few common codes have a longer explanation, all others a title.
struct CodeText: Decodable {
    enum Urgency: String, Decodable {
        case watch, soon, now

        var label: String {
            switch self {
            case .watch: "Keep an eye on it"
            case .soon: "Have it checked soon"
            case .now: "Have it checked now"
            }
        }
    }

    let title: String
    let meaning: String
    let urgency: Urgency

    static let all: [String: CodeText] = load("Codes")
    private static let titles: [String: String] = load("CodeTitles")

    /// Never just the code. An unlisted code at least says which part of the car it is about.
    static func title(_ code: String) -> String {
        all[code]?.title ?? titles[code] ?? "Fault in the \(area(code)) (no description available)"
    }

    /// The letter and the digits of a code have a fixed meaning for every brand.
    private static func area(_ code: String) -> String {
        let marks = Array(code)
        switch marks.first {
        case "C": return "brakes, steering or suspension"
        case "B": return "body, airbags or comfort systems"
        case "U": return "communication between control units"
        default: break
        }
        guard marks.count > 2 else { return "car" }
        switch marks[2] {
        case "0", "1", "2": return "fuel and air supply"
        case "3": return "ignition"
        case "4": return "emission control"
        case "5": return "speed or idle control"
        case "6": return "engine computer"
        case "7", "8", "9": return "transmission"
        default: return "engine or drivetrain"
        }
    }

    private static func load<T: Decodable>(_ name: String) -> T {
        let file = Bundle.main.url(forResource: name, withExtension: "json")!
        // The files ship with the app and a test reads them, so they cannot be missing or broken.
        return try! JSONDecoder().decode(T.self, from: Data(contentsOf: file))
    }
}

extension Finding {
    /// The title in English. Titles that start with a code get its description instead.
    var headline: String {
        guard let code, title.hasPrefix(code) else { return title }
        return CodeText.title(code)
    }

    /// The code itself, for a mechanic or for looking it up.
    var reference: String? {
        guard let code else { return nil }
        return title.hasPrefix(code) ? title : code
    }
}
