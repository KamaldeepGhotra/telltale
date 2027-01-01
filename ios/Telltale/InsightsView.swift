import Charts
import SwiftUI

/// How the car is driven and what that costs, from the drives of the last 30 days.
struct InsightsView: View {
    @State private var insights: Insights?
    @State private var wear: Wear?
    @State private var problem: String?

    var body: some View {
        NavigationStack {
            List {
                if let insights, !insights.drives.isEmpty {
                    totals(insights)
                    if insights.drives.contains(where: { $0.per100Km != nil }) { chart(insights.drives) }
                }
                if let wear, insights != nil {
                    WearSection(wear: wear) { Task { await learnAgain() } }
                }
                if let insights, !insights.drives.isEmpty {
                    Section {
                        ForEach(insights.findings.indices, id: \.self) { i in
                            HStack(alignment: .top) {
                                Image(systemName: symbol(insights.findings[i].area))
                                    .foregroundStyle(insights.findings[i].level == .watch ? .orange : .blue)
                                    .frame(width: 28)
                                FindingRow(finding: insights.findings[i])
                            }
                        }
                    } footer: {
                        Text("Counted from your recorded drives, on this phone only.")
                    }
                }
                if insights != nil {
                    Section {
                        NavigationLink { FillUpsView() } label: { Label("Fill-ups", systemImage: "fuelpump") }
                    }
                }
            }
            .overlay {
                if let problem {
                    ContentUnavailableView("Could not read the saved data", systemImage: "exclamationmark.triangle", description: Text(problem))
                } else if insights == nil {
                    ContentUnavailableView("No drives yet", systemImage: "chart.line.uptrend.xyaxis", description: Text("Record a few drives, and your habits and fuel use appear here."))
                }
            }
            .navigationTitle("Insights")
            .onAppear { Task { await load() } }
            .refreshable { await load() }
        }
    }

    private func totals(_ insights: Insights) -> some View {
        let drives = insights.drives
        let litres = drives.compactMap(\.litres).reduce(0, +)
        return Section {
            LabeledContent("Drives", value: "\(drives.count)")
            LabeledContent("Distance", value: "\(number(drives.map(\.km).reduce(0, +))) km")
            LabeledContent("Fuel", value: "\(number(litres, digits: 1)) L")
            if let price = insights.price {
                LabeledContent("Cost", value: (litres * price).formatted(.currency(code: currency)))
            }
            ForEach([DriveKind.town, .highway, .cold], id: \.self) { kind in
                if let use = drives.filter({ $0.kind == kind }).per100Km {
                    LabeledContent("\(kind.title) drives", value: "\(number(use, digits: 1)) L/100 km")
                }
            }
        } header: {
            Text("Last 30 days")
        } footer: {
            Text(insights.corrected ? "Fuel is an estimate, corrected with your fill-ups." : "Fuel is an estimate from the exhaust flow. Add two full fill-ups to correct it.")
        }
    }

    private func chart(_ drives: [DriveSummary]) -> some View {
        Section("Fuel use per drive, L/100 km") {
            Chart(drives.indices, id: \.self) { i in
                if let use = drives[i].per100Km {
                    PointMark(x: .value("Date", Date(timeIntervalSince1970: drives[i].ts)), y: .value("Fuel use", use))
                        .foregroundStyle(by: .value("Drive", drives[i].kind.title))
                        .symbol(by: .value("Drive", drives[i].kind.title))
                }
            }
            .chartForegroundStyleScale([DriveKind.cold.title: .blue, DriveKind.town.title: .orange, DriveKind.highway.title: .green])
            // Without the same list here, the legend shows some kinds twice.
            .chartSymbolScale([DriveKind.cold.title: .circle, DriveKind.town.title: .triangle, DriveKind.highway.title: .square])
            .dayAxis(drives.map(\.ts))
            .frame(height: 200)
        }
    }

    private func symbol(_ area: String) -> String {
        switch area {
        case "Fuel": "fuelpump"
        case "Short drives": "thermometer.snowflake"
        case "Idling": "pause.circle"
        case "Driving style": "gauge.with.needle"
        default: "hourglass"
        }
    }

    /// Looks at two months of readings, so it must not hold up the screen.
    private func load() async {
        let path = Database.path
        do {
            (insights, wear) = try await Task.detached {
                let history = try History.open(database: path)
                return (try history.insights(now: Date.now.timeIntervalSince1970), try history.wear())
            }.value
            problem = nil
        } catch {
            problem = error.localizedDescription
        }
    }

    private func learnAgain() async {
        let path = Database.path
        do {
            _ = try await Task.detached {
                try History.open(database: path).learnAgain(now: Date.now.timeIntervalSince1970)
            }.value
            await load()
        } catch {
            problem = error.localizedDescription
        }
    }
}

var currency: String { Locale.current.currency?.identifier ?? "USD" }

extension DriveKind {
    var title: String {
        switch self {
        case .cold: "Short, cold"
        case .town: "Town"
        case .highway: "Highway"
        }
    }
}
