import Charts
import SwiftUI

/// What is normal for this car, one line per signal, and whether the latest drives still fit.
struct WearSection: View {
    let wear: Wear
    let learnAgain: () -> Void
    @State private var asking = false

    var body: some View {
        Section {
            if wear.signals.isEmpty {
                Text("Record a few drives, and Telltale learns what is normal for your car.").foregroundStyle(.secondary)
            }
            ForEach(wear.signals, id: \.name) { signal in
                NavigationLink { WearView(signal: signal) } label: {
                    HStack(alignment: .top) {
                        Image(systemName: signal.symbol).foregroundStyle(signal.finding.level.color).frame(width: 28)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(signal.name)
                            Text(signal.finding.title).font(.subheadline).foregroundStyle(.secondary)
                        }
                    }
                }
            }
            Button("Learn again after a repair") { asking = true }
                .alert("Learn again?", isPresented: $asking) {
                    Button("Learn again", action: learnAgain)
                    Button("Cancel", role: .cancel) {}
                } message: {
                    Text("Telltale will learn your car's normal from new drives. Your recorded drives stay.")
                }
        } header: {
            Text("Your car's normal")
        } footer: {
            if let since = wear.since {
                Text("Learning from drives since \(date(since)).")
            }
        }
    }
}

/// Every drive of one signal, with the normal range behind them.
struct WearView: View {
    let signal: WearSignal

    var body: some View {
        List {
            Section { FindingRow(finding: signal.finding) }
            if !signal.points.isEmpty {
                Section {
                    Chart {
                        if let normal = signal.normal {
                            RectangleMark(yStart: .value("Lowest normal", normal.low), yEnd: .value("Highest normal", normal.high))
                                .foregroundStyle(.green.opacity(0.15))
                        }
                        ForEach(signal.points, id: \.ts) { point in
                            PointMark(x: .value("Date", Date(timeIntervalSince1970: point.ts)), y: .value(signal.name, point.value))
                        }
                    }
                    .chartYScale(domain: signal.range)
                    .dayAxis(signal.points.map(\.ts))
                    .frame(height: 220)
                } header: {
                    Text("Each drive, \(signal.unit)")
                } footer: {
                    if signal.normal != nil { Text("The green band is normal for your car.") }
                }
            }
            Section { Text(signal.explanation).font(.subheadline) } footer: {
                Text("Telltale shows changes. It does not replace a mechanic.")
            }
        }
        .navigationTitle(signal.name)
        .navigationBarTitleDisplayMode(.inline)
    }
}

extension View {
    /// Short dates. Over a few days, one per day, because the same date several times would confuse.
    func dayAxis(_ times: [Double]) -> some View {
        let days = ((times.max() ?? 0) - (times.min() ?? 0)) / 86_400
        return chartXAxis {
            AxisMarks(values: days < 5 ? .stride(by: .day) : .automatic(desiredCount: 4)) { _ in
                AxisGridLine()
                AxisValueLabel(format: .dateTime.month(.abbreviated).day())
            }
        }
    }
}

extension WearSignal {
    /// Wide enough that a harmless difference between two drives looks small.
    var range: ClosedRange<Double> {
        let values = points.map(\.value) + [normal?.low, normal?.high].compactMap { $0 }
        let low = values.min() ?? 0, high = values.max() ?? 0
        let least: Double = switch unit {
        case "V": 1
        case "rpm": 20
        case "%": 10
        default: 50
        }
        let half = max(high - low, least) * 0.55
        return (low + high) / 2 - half...(low + high) / 2 + half
    }

    var symbol: String {
        switch finding.level {
        case .ok: "checkmark.circle"
        case .notTested: "hourglass"
        case .act, .watch: "exclamationmark.triangle"
        }
    }

    var explanation: String {
        switch name {
        case "Fuel trim at idle", "Fuel trim while driving":
            "How much fuel the engine adds or takes away to keep the mixture right, with the engine warm. Above zero it adds fuel."
        case "Idle steadiness":
            "How far the engine speed swings while the car stands still with a warm engine. Less is better."
        case "Charging voltage":
            "The voltage while the car charges its battery hard. At other times it lowers the voltage to save fuel, so Live often shows less. Drives of 10 minutes or more count."
        default:
            "The fuel the engine burns to get warm after a cold start, compared with your first starts at a similar temperature. 100 % is normal."
        }
    }
}
