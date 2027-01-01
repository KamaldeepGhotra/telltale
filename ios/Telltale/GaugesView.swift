import SwiftUI

/// Chooses what the lock screen and CarPlay show during a drive.
struct GaugesView: View {
    let live: Live
    @State private var choice = GaugeChoice.load()
    @Environment(\.dismiss) private var dismiss

    private static let sets: [(name: String, left: CarGauge, right: CarGauge)] = [
        ("Telltale", .coolant, .boost),
        ("Everyday", .coolant, .battery),
        ("Turbo", .boost, .torque),
        ("Power", .power, .rpm),
        ("Economy", .fuelUse, .fuelLevel),
        ("Temperatures", .coolant, .intakeAir),
    ]

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    GaugePair(choice: choice, left: value(choice.left), right: value(choice.right))
                        .frame(height: 100)
                        .frame(maxWidth: .infinity)
                    Picker("Look", selection: $choice.look) {
                        ForEach(GaugeLook.allCases) { Text($0.rawValue.capitalized).tag($0) }
                    }
                    .pickerStyle(.segmented)
                } footer: {
                    Text(live.state == .running ? "Live values." : "Example values.")
                }
                Section("Ready-made") {
                    ForEach(Self.sets, id: \.name) { set in
                        Button {
                            choice.left = set.left
                            choice.right = set.right
                        } label: {
                            LabeledContent(set.name, value: "\(set.left.name) and \(set.right.name)")
                        }
                        .foregroundStyle(.primary)
                    }
                }
                Section {
                    picker("Left", $choice.left)
                    picker("Right", $choice.right)
                } header: {
                    Text("Your own")
                } footer: {
                    Text("Choose while parked. The gauges start when Telltale is open during a recording.")
                }
            }
            .navigationTitle("CarPlay gauges")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { Button("Done") { dismiss() } }
            .onChange(of: choice) { choice.save() }
        }
    }

    private func picker(_ side: String, _ gauge: Binding<CarGauge>) -> some View {
        Picker(side, selection: gauge) {
            ForEach(CarGauge.groups, id: \.name) { group in
                Section(group.name) { ForEach(group.gauges) { Text($0.name).tag($0) } }
            }
        }
    }

    private func value(_ gauge: CarGauge) -> Double? {
        live.state == .running ? live.value(of: gauge) : gauge.range.lowerBound + 0.6 * (gauge.range.upperBound - gauge.range.lowerBound)
    }
}
