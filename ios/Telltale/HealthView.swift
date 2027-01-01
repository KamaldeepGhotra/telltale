import SwiftUI

/// "Is my car all right?" on one screen, with the reasons.
struct HealthView: View {
    let recording: Bool
    @State private var choosing = false
    @State private var found: FoundBackup?
    @State private var restoring: String?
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
                        NavigationLink { ServiceView() } label: { Label("Service", systemImage: "wrench.and.screwdriver") }
                        NavigationLink { BatteryView() } label: { Label("Battery", systemImage: "minus.plus.batteryblock") }
                        NavigationLink { NotesView() } label: { Label("Notes", systemImage: "note.text") }
                    }
                }
                if overview != nil {
                    Section {
                        ShareLink("Back up everything", item: Backup(), preview: SharePreview("Telltale backup"))
                    } footer: {
                        Text("Deleting the app deletes your drives. The backup is one file with all of them and the car's VIN, so keep it private.")
                    }
                }
                Section {
                    Button("Restore a backup", systemImage: "arrow.counterclockwise") { choosing = true }.disabled(recording)
                    if let restoring { Text(restoring).foregroundStyle(.secondary) }
                }
                if let health {
                    Section {
                        LabeledContent("Check-engine light", value: health.milOn ? "On" : "Off")
                        LabeledContent("Self-tests", value: health.incomplete.isEmpty ? "All finished" : "Not finished: \(health.incomplete)")
                        if health.codes.isEmpty { LabeledContent("Trouble codes", value: "None") }
                        ForEach(health.codes.map(\.code), id: \.self) { code in
                            LabeledContent(CodeText.title(code), value: code)
                        }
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
            .fileImporter(isPresented: $choosing, allowedContentTypes: [.data]) { inspect($0) }
            .alert("Replace all drives?", isPresented: Binding(get: { found != nil }, set: { if !$0 { found = nil } }), presenting: found) { backup in
                Button("Replace", role: .destructive) { restore(backup) }
            } message: { backup in
                Text("The backup holds \(backup.drives) drives. They replace everything in the app now.")
            }
            .onAppear { Task { await load() } }
            .refreshable { await load() }
        }
    }

    private struct FoundBackup {
        let file: URL
        let drives: Int64
    }

    /// Works on a copy, because access to the chosen file ends here.
    private func inspect(_ result: Result<URL, Error>) {
        do {
            let chosen = try result.get()
            let access = chosen.startAccessingSecurityScopedResource()
            defer { if access { chosen.stopAccessingSecurityScopedResource() } }
            let copy = URL.temporaryDirectory.appending(path: "restore.sqlite")
            try? FileManager.default.removeItem(at: copy)
            try FileManager.default.copyItem(at: chosen, to: copy)
            found = FoundBackup(file: copy, drives: try drivesInBackup(backup: copy.path(percentEncoded: false)))
            restoring = nil
        } catch {
            restoring = "This file is not a Telltale backup, or it is damaged."
        }
    }

    private func restore(_ backup: FoundBackup) {
        // A drive may have started by itself in the meantime.
        guard !recording else { return restoring = "Not restored, because a drive is being recorded." }
        do {
            try restoreBackup(database: Database.path, backup: backup.file.path(percentEncoded: false))
            restoring = "Restored \(backup.drives) drives."
        } catch {
            restoring = "Not restored: \(error.localizedDescription)"
        }
        try? FileManager.default.removeItem(at: backup.file)
        Task { await load() }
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

    /// New drives are measured here first, so it must not hold up the screen.
    private func load() async {
        let path = Database.path
        do {
            var (overview, health) = try await Task.detached {
                let history = try History.open(database: path)
                return (try history.overview(now: Date.now.timeIntervalSince1970), try history.health())
            }.value
            if let findings = overview?.findings { overview?.findings = findings.readable }
            (self.overview, self.health) = (overview, health)
            problem = nil
        } catch {
            problem = error.localizedDescription
        }
    }
}

/// Written only when the user picks where to save it.
struct Backup: Transferable {
    static var transferRepresentation: some TransferRepresentation {
        FileRepresentation(exportedContentType: .data) { _ in
            let day = Date.now.formatted(.iso8601.year().month().day())
            let url = URL.temporaryDirectory.appending(path: "telltale-\(day).sqlite")
            try? FileManager.default.removeItem(at: url)
            try History.open(database: Database.path).backUp(path: url.path(percentEncoded: false))
            return SentTransferredFile(url)
        }
    }
}
