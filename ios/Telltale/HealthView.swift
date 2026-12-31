import SwiftUI

/// "Is my car all right?" on one screen, with the reasons.
struct HealthView: View {
    @State private var overview: Overview?
    @State private var health: Health?
    @State private var problem: String?

    var body: some View {
        NavigationStack {
            List {
                if let overview {
                    Section {
                        Label(headline(overview.level), systemImage: overview.level.symbol)
                            .font(.title2.bold())
                            .foregroundStyle(overview.level.color)
                    } footer: {
                        Text(basis(overview))
                    }
                    if !overview.findings.isEmpty {
                        Section("Why") {
                            ForEach(overview.findings.indices, id: \.self) { i in
                                HStack(alignment: .top) {
                                    Image(systemName: overview.findings[i].level.symbol)
                                        .foregroundStyle(overview.findings[i].level.color)
                                    FindingRow(finding: overview.findings[i])
                                }
                            }
                        }
                    }
                    Section {
                        NavigationLink { BatteryView() } label: { Label("Battery", systemImage: "minus.plus.batteryblock") }
                        NavigationLink { NotesView() } label: { Label("Notes", systemImage: "note.text") }
                    }
                }
                if let health {
                    Section {
                        LabeledContent("Check-engine light", value: health.milOn ? "On" : "Off")
                        LabeledContent("Self-tests", value: health.incomplete.isEmpty ? "All finished" : "Not finished: \(health.incomplete)")
                        LabeledContent("Trouble codes", value: health.codes.isEmpty ? "None" : health.codes.map(\.code).joined(separator: ", "))
                    } header: {
                        Text("Last connection, \(date(health.checkedTs))")
                    } footer: {
                        Text("This app does not see everything, and it does not replace a mechanic.")
                    }
                }
            }
            .overlay {
                if let problem {
                    ContentUnavailableView("Could not read the saved data", systemImage: "exclamationmark.triangle", description: Text(problem))
                } else if overview == nil {
                    ContentUnavailableView("Not checked yet", systemImage: "heart.text.square", description: Text("The car is checked every time you connect."))
                }
            }
            .navigationTitle("Health")
            .onAppear(perform: load)
            .refreshable { load() }
        }
    }

    private func headline(_ level: Level) -> String {
        switch level {
        case .act: "Needs attention"
        case .watch: "Something to keep an eye on"
        case .ok: "No known problems"
        case .notTested: "Not checked yet"
        }
    }

    private func basis(_ overview: Overview) -> String {
        let drives = overview.drives == 1 ? "the latest drive" : "the latest \(overview.drives) drives"
        let seen = overview.drives == 0 ? "No drives recorded yet." : "Based on \(drives)."
        guard let ts = overview.scanTs else { return "\(seen) Not scanned yet, so much is still unknown." }
        let old = Date.now.timeIntervalSince1970 - ts > 30 * 86_400
        return "\(seen) Last scan: \(date(ts)).\(old ? " Time for a new one." : "")"
    }

    private func load() {
        do {
            let history = try History.open(database: Database.path)
            overview = try history.overview(now: Date.now.timeIntervalSince1970)
            health = try history.health()
            problem = nil
        } catch {
            problem = error.localizedDescription
        }
    }
}

struct CodeText: Decodable {
    enum Urgency: String, Decodable {
        case watch, soon, now

        var label: String {
            switch self {
            case .watch: "Keep an eye on it"
            case .soon: "Have it checked soon"
            case .now: "Have it checked now"
            }
        }
    }

    let title: String
    let meaning: String
    let urgency: Urgency

    static let all: [String: CodeText] = {
        let file = Bundle.main.url(forResource: "Codes", withExtension: "json")!
        // The file ships with the app and a test reads it, so it cannot be missing or broken.
        return try! JSONDecoder().decode([String: CodeText].self, from: Data(contentsOf: file))
    }()
}
