extension Live {
    /// `nil` if the value was never received, or may be old.
    func value(of gauge: CarGauge) -> Double? {
        // With the engine stopped, the recorder asks only for the engine speed.
        if state != .running, ![.rpm, .coolant, .fuelLevel, .outsideAir].contains(gauge) { return nil }
        return switch gauge {
        case .speed: speedKmh
        case .rpm: rpm
        case .fuelLevel: fuelLevelPct
        case .coolant: coolantC
        case .battery: voltage
        case .boost: boostBar
        case .torque: torqueNm
        case .power: powerHp
        case .load: loadPct
        case .throttle: throttlePct
        case .fuelPressure: fuelPressureBar
        case .fuelUse: litresPer100Km
        case .intakeAir: intakeAirC
        case .outsideAir: outsideAirC
        }
    }
}
