import Foundation

/// Every gauge that can be chosen. All of them show values that are recorded on each drive anyway.
enum CarGauge: String, Codable, CaseIterable, Identifiable {
    case speed, rpm, fuelLevel, coolant, battery
    case boost, torque, power, load, throttle, fuelPressure
    case fuelUse, intakeAir, outsideAir

    static let groups: [(name: String, gauges: [CarGauge])] = [
        ("Dashboard", [.speed, .rpm, .fuelLevel, .coolant, .battery]),
        ("Performance", [.boost, .torque, .power, .load, .throttle, .fuelPressure]),
        ("Fuel and air", [.fuelUse, .intakeAir, .outsideAir]),
    ]

    var id: Self { self }

    var name: String {
        switch self {
        case .speed: "Speed"
        case .rpm: "Engine"
        case .fuelLevel: "Fuel level"
        case .coolant: "Coolant"
        case .battery: "Voltage"
        case .boost: "Boost"
        case .torque: "Torque"
        case .power: "Power"
        case .load: "Load"
        case .throttle: "Throttle"
        case .fuelPressure: "Fuel press."
        case .fuelUse: "Fuel use"
        case .intakeAir: "Intake air"
        case .outsideAir: "Outside"
        }
    }

    var unit: String {
        switch self {
        case .speed: "km/h"
        case .rpm: "rpm"
        case .fuelLevel, .load, .throttle: "%"
        case .coolant, .intakeAir, .outsideAir: "°C"
        case .battery: "V"
        case .boost, .fuelPressure: "bar"
        case .torque: "Nm"
        case .power: "hp"
        case .fuelUse: "L/100"
        }
    }

    var digits: Int {
        switch self {
        case .battery, .boost, .fuelUse: 1
        default: 0
        }
    }

    /// From an empty to a full dial. Values beyond it still show as a number.
    var range: ClosedRange<Double> {
        switch self {
        case .speed: 0...200
        case .rpm: 0...7000
        case .fuelLevel, .load, .throttle: 0...100
        case .coolant: 40...130
        case .battery: 11...16
        case .boost: 0...1.6
        case .torque: 0...300
        case .power: 0...160
        case .fuelPressure: 0...250
        case .fuelUse: 0...20
        case .intakeAir: -20...80
        case .outsideAir: -30...50
        }
    }

    func text(_ value: Double?) -> String {
        guard let value else { return "–" }
        // Without this, a small negative number would show as "-0".
        let scale = digits == 0 ? 1.0 : 10.0
        let rounded = (value * scale).rounded() / scale + 0
        return rounded.formatted(.number.precision(.fractionLength(digits)).grouping(.never))
    }
}

enum GaugeLook: String, Codable, CaseIterable, Identifiable {
    case ring, needle, digital
    var id: Self { self }
}

struct GaugeChoice: Codable, Hashable {
    var left = CarGauge.coolant
    var right = CarGauge.boost
    var look = GaugeLook.ring

    private static let key = "gauges"

    static func load(from defaults: UserDefaults = .standard) -> GaugeChoice {
        defaults.data(forKey: key).flatMap { try? JSONDecoder().decode(GaugeChoice.self, from: $0) } ?? GaugeChoice()
    }

    func save(to defaults: UserDefaults = .standard) {
        defaults.set(try? JSONEncoder().encode(self), forKey: Self.key)
    }
}
