import SwiftUI

/// Large numbers and one button, so that a glance is enough.
struct LiveView: View {
    let drive: Drive
    let auto: AutoRecord
    /// The adapter takes one connection at a time.
    let scanning: Bool
    @State private var choosingGauges = false

    var body: some View {
        VStack(spacing: 20) {
            Label(status, systemImage: drive.active ? "dot.radiowaves.left.and.right" : "bolt.slash")
                .font(.title3)
                .foregroundStyle(drive.active ? .primary : .secondary)
            if let problem = drive.problem ?? auto.problem {
                Text(problem).foregroundStyle(.red).multilineTextAlignment(.center)
            }
            ForEach(drive.live.warnings, id: \.title) { warning in
                Label(warning.title, systemImage: "exclamationmark.triangle.fill").font(.headline).foregroundStyle(.red)
            }
            if let verdict = drive.verdict {
                Text(verdict).font(.headline).multilineTextAlignment(.center)
            }
            if drive.live.state == .running {
                Text("You can switch to another app. Do not swipe Telltale away.")
                    .font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center)
            }
            Spacer(minLength: 0)
            VStack(spacing: 0) {
                Text(number(drive.live.speedKmh))
                    .font(.system(size: 130, weight: .bold, design: .rounded))
                    .minimumScaleFactor(0.5)
                Text("km/h").font(.title2).foregroundStyle(.secondary)
            }
            .accessibilityElement(children: .combine)
            LazyVGrid(columns: [GridItem(), GridItem()], spacing: 20) {
                value("RPM", number(drive.live.rpm), "")
                value("Coolant", number(drive.live.coolantC), "°C")
                value("Voltage", number(drive.live.voltage, digits: 1), "V")
                value("Fuel trim", number(drive.live.longTrimPct, digits: 1), "%")
            }
            Spacer(minLength: 0)
            Button("CarPlay gauges", systemImage: "gauge.with.needle") { choosingGauges = true }
            buttons
        }
        .monospacedDigit()
        .padding()
        .sheet(isPresented: $choosingGauges) { GaugesView(live: drive.live) }
        #if DEBUG
        .task {
            if UserDefaults.standard.bool(forKey: "simulator") { drive.start(over: SimulatorLink()) }
        }
        #endif
    }

    private var status: String {
        guard drive.active else { return auto.waiting ? "Waiting for the car" : "Not connected" }
        if drive.stopping { return "Saving" }
        return switch drive.live.state {
        case .connecting: "Connecting"
        case .waitingForEngine: "Connected. Start the engine."
        case .running: "Recording"
        case .paused: "Engine stopped"
        case .ended: "Saving"
        }
    }

    @ViewBuilder private var buttons: some View {
        if drive.active {
            Button { drive.stop() } label: { Text("Stop").frame(maxWidth: .infinity) }
                .buttonStyle(.bordered)
                .controlSize(.extraLarge)
                .disabled(drive.stopping)
        } else {
            Button {
                drive.start(over: BluetoothLink())
                // For warnings while another app is on screen. iOS asks only the first time.
                Task { _ = await Reminders.ask() }
            } label: { Text("Connect").frame(maxWidth: .infinity) }
                .buttonStyle(.borderedProminent)
                .controlSize(.extraLarge)
                .disabled(scanning)
            Toggle("Record drives automatically", isOn: Binding(get: { auto.enabled }, set: turn))
            if auto.enabled {
                Text(auto.knowsAdapter ? "Leave Bluetooth on and do not swipe Telltale away." : "Tap Connect in the car once, so that Telltale knows your adapter.")
                    .font(.footnote).foregroundStyle(.secondary)
            }
            #if DEBUG
            Button("Use simulator") { drive.start(over: SimulatorLink()) }.disabled(scanning)
            #endif
        }
    }

    /// Without permission for notifications, drives are still recorded.
    private func turn(_ on: Bool) {
        auto.set(on)
        if on { Task { _ = await Reminders.ask() } }
    }

    private func value(_ name: String, _ number: String, _ unit: String) -> some View {
        VStack {
            HStack(alignment: .firstTextBaseline, spacing: 4) {
                Text(number).font(.system(size: 44, weight: .semibold, design: .rounded))
                Text(unit).foregroundStyle(.secondary)
            }
            Text(name).foregroundStyle(.secondary)
        }
        .accessibilityElement(children: .combine)
    }
}

/// A dash for values that were never received, so that they cannot be mistaken for zero.
func number(_ value: Double?, digits: Int = 0) -> String {
    value?.formatted(.number.precision(.fractionLength(digits)).grouping(.never)) ?? "–"
}
