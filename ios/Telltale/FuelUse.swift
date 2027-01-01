extension DriveSummary {
    var per100Km: Double? { [self].per100Km }
}

extension [DriveSummary] {
    /// Fuel use of all of them together. Moving the car a few metres says nothing about it.
    var per100Km: Double? {
        let measured = filter { $0.litres != nil }
        let km = measured.map(\.km).reduce(0, +)
        return km >= 1 ? measured.compactMap(\.litres).reduce(0, +) / km * 100 : nil
    }
}
