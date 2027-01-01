import SwiftUI

@main
struct TelltaleApp: App {
    @State private var drive: Drive
    @State private var scan = CarScan()
    @State private var auto: AutoRecord
    @Environment(\.scenePhase) private var phase

    init() {
        // If this fails, the Trips screen fails in the same way and shows the reason.
        try? finishInterruptedTrips(database: Database.path)
        // Here and not in a view, because iOS can start the app in the background without a screen.
        let drive = Drive()
        let gauges = DriveGauges()
        drive.onLive = { gauges.show($0) }
        drive.onWarning = { $0.notify() }
        _drive = State(initialValue: drive)
        _auto = State(initialValue: AutoRecord(drive: drive) { BluetoothLink(waitingFor: $0, delay: $1) })
    }

    var body: some Scene {
        WindowGroup {
            TabView {
                Tab("Live", systemImage: "gauge.with.needle") { LiveView(drive: drive, auto: auto, scanning: scan.active) }
                Tab("Scan", systemImage: "stethoscope") { ScanView(scan: scan, recording: drive.active) }
                Tab("Trips", systemImage: "road.lanes") { TripsView() }
                Tab("Insights", systemImage: "chart.line.uptrend.xyaxis") { InsightsView() }
                Tab("Health", systemImage: "heart.text.square") { HealthView(recording: drive.active) }
            }
            // A drive brings a new odometer reading, which can move the dates.
            .onChange(of: drive.active) { _, active in
                auto.driveChanged(active: active)
                if !active { Task { await Reminders.update() } }
            }
            .onChange(of: scan.active) { _, active in auto.scanChanged(active: active) }
            .onChange(of: phase) { _, phase in if phase == .active { auto.appOpened() } }
        }
    }
}
