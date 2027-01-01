import SwiftUI

@main
struct TelltaleApp: App {
    @State private var drive = Drive()
    @State private var scan = CarScan()

    init() {
        // If this fails, the Trips screen fails in the same way and shows the reason.
        try? finishInterruptedTrips(database: Database.path)
    }

    var body: some Scene {
        WindowGroup {
            TabView {
                Tab("Live", systemImage: "gauge.with.needle") { LiveView(drive: drive, scanning: scan.active) }
                Tab("Scan", systemImage: "stethoscope") { ScanView(scan: scan, recording: drive.active) }
                Tab("Trips", systemImage: "road.lanes") { TripsView() }
                Tab("Insights", systemImage: "chart.line.uptrend.xyaxis") { InsightsView() }
                Tab("Health", systemImage: "heart.text.square") { HealthView() }
            }
            // A drive brings a new odometer reading, which can move the dates.
            .onChange(of: drive.active) { _, active in
                if !active { Task { await Reminders.update() } }
            }
        }
    }
}
