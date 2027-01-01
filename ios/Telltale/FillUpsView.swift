import SwiftUI

/// What the pump showed. From one full tank to the next, this is the car's real fuel use.
struct FillUpsView: View {
    @State private var fillUps: [FillUp] = []
    @State private var odometer: Double?
    @State private var adding = false
    @State private var problem: String?

    var body: some View {
        List {
            Section {
                Button("Add a fill-up", systemImage: "plus") { adding = true }
            } footer: {
                Text("Fill until the pump stops by itself, and note every fill-up. Two full tanks with most drives in between recorded are enough to correct the fuel estimate.")
            }
            if let problem { Text(problem).foregroundStyle(.red) }
            ForEach(fillUps, id: \.id) { fill in
                VStack(alignment: .leading, spacing: 4) {
                    Text("\(number(fill.litres, digits: 1)) L at \(number(fill.km)) km").font(.headline)
                    Text(detail(fill)).font(.subheadline).foregroundStyle(.secondary)
                }
                .swipeActions { Button("Delete", role: .destructive) { attempt { try $0.deleteFillUp(fillUp: fill.id) } } }
            }
        }
        .navigationTitle("Fill-ups")
        .navigationBarTitleDisplayMode(.inline)
        .onAppear { attempt { _ in } }
        .sheet(isPresented: $adding, onDismiss: { attempt { _ in } }) { FillUpForm(odometer: odometer) }
    }

    private func detail(_ fill: FillUp) -> String {
        var parts = [Date(timeIntervalSince1970: fill.ts).formatted(date: .abbreviated, time: .omitted)]
        if let paid = fill.paid { parts.append(paid.formatted(.currency(code: currency))) }
        if let use = fill.per100Km { parts.append("\(number(use, digits: 1)) L/100 km") }
        if !fill.isFull { parts.append("not full") }
        return parts.joined(separator: ", ")
    }

    /// Does the work, then shows the current list.
    private func attempt(_ work: (History) throws -> Void) {
        do {
            let history = try History.open(database: Database.path)
            try work(history)
            fillUps = try history.fillUps()
            odometer = try history.maintenance(now: Date.now.timeIntervalSince1970)?.odometerKm
            problem = nil
        } catch {
            problem = error.localizedDescription
        }
    }
}

private struct FillUpForm: View {
    let odometer: Double?

    @Environment(\.dismiss) private var dismiss
    @State private var date = Date.now
    @State private var km: Double?
    @State private var litres: Double?
    @State private var paid: Double?
    @State private var full = true
    @State private var problem: String?

    var body: some View {
        NavigationStack {
            Form {
                if let problem { Text(problem).foregroundStyle(.red) }
                Section {
                    DatePicker("When", selection: $date, in: ...Date.now)
                    field("Odometer, km", $km, digits: 0)
                    field("Litres", $litres, digits: 3)
                    field("Paid (optional)", $paid, digits: 2)
                    Toggle("Filled until the pump stopped", isOn: $full)
                } footer: {
                    Text("The odometer shows the last connection. Correct it if you drove since then.")
                }
            }
            .navigationTitle("Fill-up")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save", action: save).disabled((km ?? 0) <= 0 || (litres ?? 0) <= 0 || (paid ?? 1) <= 0)
                }
            }
            .onAppear { km = odometer?.rounded() }
        }
    }

    private func field(_ title: String, _ value: Binding<Double?>, digits: Int) -> some View {
        LabeledContent(title) {
            TextField("none", value: value, format: .number.precision(.fractionLength(0...digits)))
                .keyboardType(.decimalPad)
                .multilineTextAlignment(.trailing)
        }
    }

    private func save() {
        guard let km, let litres else { return }
        do {
            _ = try History.open(database: Database.path).addFillUp(ts: date.timeIntervalSince1970, km: km, litres: litres, isFull: full, paid: paid)
            dismiss()
        } catch {
            problem = error.localizedDescription
        }
    }
}
