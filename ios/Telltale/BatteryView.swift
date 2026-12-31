import Charts
import SwiftUI

/// How far the voltage falls at each engine start. A cold engine always pulls it down further, so
/// the colour shows the temperature.
struct BatteryView: View {
    @State private var battery: Battery?
    @State private var problem: String?

    var body: some View {
        List {
            if let problem { Text(problem).foregroundStyle(.red) }
            if let battery {
                Section {
                    if let verdict = battery.verdict {
                        FindingRow(finding: verdict)
                    } else if battery.starts.count < battery.needed {
                        Text("\(battery.starts.count) of \(battery.needed) starts recorded. After that, new starts are compared with older ones at a similar temperature.")
                    } else {
                        Text("There are not enough starts at a similar temperature to compare yet.")
                    }
                } footer: {
                    Text("To record a start: switch the ignition on, tap Connect, wait about 10 seconds, then start the engine.")
                }
                if !battery.starts.isEmpty {
                    Section("Voltage drop when starting, V") {
                        Chart(battery.starts, id: \.ts) { start in
                            PointMark(x: .value("Date", Date(timeIntervalSince1970: start.ts)), y: .value("Drop", start.dipV))
                                .foregroundStyle(by: .value("Engine", group(start.coolantC)))
                        }
                        .chartForegroundStyleScale(["Below 0 °C": .blue, "0 to 30 °C": .green, "Above 30 °C": .orange, "Not known": .gray])
                        .frame(height: 220)
                    }
                }
            }
        }
        .navigationTitle("Battery")
        .navigationBarTitleDisplayMode(.inline)
        .onAppear {
            do {
                battery = try History.open(database: Database.path).battery()
            } catch {
                problem = error.localizedDescription
            }
        }
    }

    private func group(_ celsius: Double?) -> String {
        guard let celsius else { return "Not known" }
        return celsius < 0 ? "Below 0 °C" : celsius <= 30 ? "0 to 30 °C" : "Above 30 °C"
    }
}
