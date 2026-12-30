import SwiftUI

@main
struct TelltaleApp: App {
    @State private var drive = Drive()

    init() {
        // If this fails, the Trips screen fails in the same way and shows the reason.
        try? finishInterruptedTrips(database: Database.path)
    }

    var body: some Scene {
        WindowGroup {
            TabView {
                Tab("Live", systemImage: "gauge.with.needle") { LiveView(drive: drive) }
                Tab("Trips", systemImage: "road.lanes") { TripsView() }
                Tab("Health", systemImage: "heart.text.square") { HealthView() }
            }
        }
    }
}
