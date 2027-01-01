import Charts
import SwiftUI

struct TripsView: View {
    @State private var trips: [Trip] = []
    @State private var problem: String?
    @State private var toDelete: Trip?

    var body: some View {
        NavigationStack {
            List(trips, id: \.id) { trip in
                NavigationLink {
                    TripView(trip: trip)
                } label: {
                    VStack(alignment: .leading) {
                        Text(date(trip.startTs)).font(.headline)
                        Text(summary(trip)).foregroundStyle(.secondary)
                    }
                }
                .swipeActions {
                    // A trip that is being recorded cannot be deleted.
                    if trip.endTs != nil {
                        Button("Delete", systemImage: "trash") { toDelete = trip }.tint(.red)
                    }
                }
            }
            .overlay {
                if let problem {
                    ContentUnavailableView("Could not read trips", systemImage: "exclamationmark.triangle", description: Text(problem))
                } else if trips.isEmpty {
                    ContentUnavailableView("No trips yet", systemImage: "road.lanes", description: Text("Connect on the Live screen before you start the engine."))
                }
            }
            .navigationTitle("Trips")
            .alert("Delete this trip?", isPresented: Binding(get: { toDelete != nil }, set: { if !$0 { toDelete = nil } }), presenting: toDelete) { trip in
                Button("Delete", role: .destructive) { delete(trip) }
            } message: { trip in
                Text("\(date(trip.startTs)), \(summary(trip)). This cannot be undone.")
            }
            .onAppear(perform: load)
            .refreshable { load() }
        }
    }

    private func delete(_ trip: Trip) {
        do {
            _ = try History.open(database: Database.path).deleteTrip(trip: trip.id)
            load()
        } catch {
            problem = error.localizedDescription
        }
    }

    private func load() {
        do {
            trips = try History.open(database: Database.path).trips()
            problem = nil
        } catch {
            problem = error.localizedDescription
        }
    }
}

func date(_ timestamp: Double) -> String {
    Date(timeIntervalSince1970: timestamp).formatted(date: .abbreviated, time: .shortened)
}

func summary(_ trip: Trip) -> String {
    guard let end = trip.endTs else { return "Recording now" }
    let minutes = number((end - trip.startTs) / 60)
    return "\(number(trip.distanceKm, digits: 1)) km in \(minutes) min"
}

struct TripView: View {
    let trip: Trip

    private struct Series: Identifiable {
        let id: String
        let title: String
        let points: [Point]
    }

    @State private var series: [Series] = []
    @State private var findings: [Finding] = []
    @State private var notes: [Note] = []
    @State private var highlights: Highlights?
    @State private var problem: String?

    /// Names as the Rust core stores them, with the title to show.
    private let signals = [
        ("vehicle speed", "Speed, km/h"),
        ("engine speed", "Engine speed, rpm"),
        ("coolant temp", "Coolant, °C"),
        ("control module voltage", "Voltage, V"),
        ("long-term fuel trim", "Long-term fuel trim, %"),
        ("boost pressure", "Boost, kPa (100 is outside air)"),
        ("fuel rail pressure", "Fuel pressure, kPa"),
    ]

    var body: some View {
        List {
            Section {
                LabeledContent("Distance", value: "\(number(trip.distanceKm, digits: 1)) km")
                LabeledContent("Fuel (estimate)", value: "\(number(trip.fuelUsedL, digits: 2)) L")
                // Moving the car a few metres says nothing about its fuel use.
                if let km = trip.distanceKm, km >= 1, let litres = trip.fuelUsedL {
                    LabeledContent("Fuel use", value: "\(number(litres / km * 100, digits: 1)) L/100 km")
                }
            } footer: {
                Text("Worked out from the exhaust flow. Fill-ups on the Insights screen make it more exact.")
            }
            if let problem { Text(problem).foregroundStyle(.red) }
            if let highlights {
                Section("Highlights") {
                    row("Top speed", highlights.topSpeedKmh, 0, "km/h")
                    LabeledContent("Moving", value: "\(number(highlights.movingS / 60)) min")
                    LabeledContent("Standing still", value: "\(number(highlights.standingS / 60)) min")
                    // A gentle drive never needs the turbo.
                    row("Peak boost", highlights.peakBoostBar.flatMap { $0 > 0 ? $0 : nil }, 1, "bar")
                    row("Peak torque", highlights.peakTorqueNm, 0, "Nm")
                    row("Peak power", highlights.peakPowerHp, 0, "hp")
                }
            }
            if !notes.isEmpty {
                Section("Notes") { ForEach(notes, id: \.id) { Text($0.text) } }
            }
            if !findings.isEmpty {
                Section("Check of this drive") {
                    ForEach(findings.indices, id: \.self) { i in
                        HStack(alignment: .top) {
                            Image(systemName: findings[i].level.symbol).foregroundStyle(findings[i].level.color)
                            FindingRow(finding: findings[i])
                        }
                    }
                }
            }
            ForEach(series) { series in
                Section(series.title) {
                    Chart(series.points, id: \.ts) { point in
                        LineMark(x: .value("Minutes", (point.ts - trip.startTs) / 60), y: .value(series.title, point.value))
                    }
                    .chartXAxisLabel("minutes")
                    .frame(height: 160)
                }
            }
        }
        .navigationTitle(date(trip.startTs))
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            if trip.endTs != nil {
                ShareLink(item: TripFile(trip: trip), preview: SharePreview("Trip, \(date(trip.startTs))"))
            }
        }
        .task {
            do {
                let history = try History.open(database: Database.path)
                if trip.endTs != nil { findings = try history.checkTrip(trip: trip.id) }
                if trip.endTs != nil { highlights = try history.highlights(trip: trip.id) }
                notes = try history.notes().filter { $0.trip == trip.id }
                series = try signals.compactMap { signal, title in
                    let points = thin(try history.samples(trip: trip.id, signal: signal))
                    return points.isEmpty ? nil : Series(id: signal, title: title, points: points)
                }
            } catch {
                problem = error.localizedDescription
            }
        }
    }

    /// Nothing for what this drive did not record.
    @ViewBuilder private func row(_ name: String, _ value: Double?, _ digits: Int, _ unit: String) -> some View {
        if let value { LabeledContent(name, value: "\(number(value, digits: digits)) \(unit)") }
    }
}

/// Written only when the user picks where to send it.
struct TripFile: Transferable {
    let trip: Trip

    static var transferRepresentation: some TransferRepresentation {
        FileRepresentation(exportedContentType: .commaSeparatedText) { file in
            let csv = try History.open(database: Database.path).exportCsv(trip: file.trip.id)
            let url = URL.temporaryDirectory.appending(path: "telltale-trip-\(file.trip.id).csv")
            try csv.write(to: url, atomically: true, encoding: .utf8)
            return SentTransferredFile(url)
        }
    }
}

/// A chart is a few hundred pixels wide. Keeping the lowest and highest value of each group means
/// that short spikes stay visible.
func thin(_ points: [Point], groups: Int = 200) -> [Point] {
    guard points.count > groups * 2 else { return points }
    let size = (points.count + groups - 1) / groups
    return stride(from: 0, to: points.count, by: size).flatMap { start -> [Point] in
        let group = points[start..<min(start + size, points.count)]
        let low = group.min { $0.value < $1.value }!
        let high = group.max { $0.value < $1.value }!
        if low.ts == high.ts { return [low] }
        return low.ts < high.ts ? [low, high] : [high, low]
    }
}
