import SwiftUI

/// Things the car's computer cannot know, such as a noise or a smell.
struct NotesView: View {
    @State private var notes: [Note] = []
    @State private var trips: [Int64: Trip] = [:]
    @State private var text = ""
    @State private var problem: String?

    var body: some View {
        List {
            Section {
                TextField("Heard a rattle when braking", text: $text, axis: .vertical)
                Button("Add note", action: add).disabled(trimmed.isEmpty)
            } footer: {
                Text("Only write while parked. A note is linked to the drive you just made.")
            }
            if let problem { Text(problem).foregroundStyle(.red) }
            ForEach(notes, id: \.id) { note in
                Section(date(note.ts)) {
                    Text(note.text)
                    if let id = note.trip, let trip = trips[id] {
                        NavigationLink("Drive: \(summary(trip))") { TripView(trip: trip) }
                    }
                }
                .swipeActions { Button("Delete", role: .destructive) { delete(note) } }
            }
        }
        .navigationTitle("Notes")
        .navigationBarTitleDisplayMode(.inline)
        .onAppear(perform: load)
    }

    private var trimmed: String { text.trimmingCharacters(in: .whitespacesAndNewlines) }

    private func add() {
        attempt { history in
            guard try history.addNote(ts: Date.now.timeIntervalSince1970, text: trimmed) else { return }
            text = ""
        }
    }

    private func delete(_ note: Note) {
        attempt { try $0.deleteNote(note: note.id) }
    }

    private func load() { attempt { _ in } }

    /// Does the work, then shows the current notes.
    private func attempt(_ work: (History) throws -> Void) {
        do {
            let history = try History.open(database: Database.path)
            try work(history)
            notes = try history.notes()
            trips = Dictionary(uniqueKeysWithValues: try history.trips().map { ($0.id, $0) })
            problem = nil
        } catch {
            problem = error.localizedDescription
        }
    }
}
