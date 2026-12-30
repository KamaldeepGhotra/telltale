import SwiftUI

struct HealthView: View {
    @State private var health: Health?
    @State private var problem: String?

    var body: some View {
        NavigationStack {
            List {
                if let health {
                    Section {
                        LabeledContent("Check-engine light", value: health.milOn ? "On" : "Off")
                        LabeledContent("Self-tests", value: health.incomplete.isEmpty ? "All finished" : "Not finished: \(health.incomplete)")
                        LabeledContent("Last checked", value: date(health.checkedTs))
                    }
                    Section {
                        if health.codes.isEmpty { Text("No standard trouble codes") }
                        ForEach(health.codes, id: \.self) { CodeRow(code: $0) }
                    } header: {
                        Text("Trouble codes")
                    } footer: {
                        Text("Volkswagen's own fault memory is not read, so no codes here does not prove that there is no fault. This app does not replace a mechanic.")
                    }
                }
            }
            .overlay {
                if let problem {
                    ContentUnavailableView("Could not read the last check", systemImage: "exclamationmark.triangle", description: Text(problem))
                } else if health == nil {
                    ContentUnavailableView("Not checked yet", systemImage: "heart.text.square", description: Text("The car is checked every time you connect."))
                }
            }
            .navigationTitle("Health")
            .onAppear(perform: load)
            .refreshable { load() }
        }
    }

    private func load() {
        do {
            health = try History.open(database: Database.path).health()
            problem = nil
        } catch {
            problem = error.localizedDescription
        }
    }
}

private struct CodeRow: View {
    let code: Code

    var body: some View {
        let text = CodeText.all[code.code]
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(code.code).font(.headline.monospaced())
                Text(code.kind == "pending" ? "Pending" : "Stored").foregroundStyle(.secondary)
                Spacer()
                if let text { Text(text.urgency.label).foregroundStyle(text.urgency == .now ? .red : .orange) }
            }
            Text(text?.title ?? "No description yet").font(.subheadline.bold())
            if let text { Text(text.meaning).font(.subheadline) }
            Text("First seen \(date(code.firstSeenTs))").font(.caption).foregroundStyle(.secondary)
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
