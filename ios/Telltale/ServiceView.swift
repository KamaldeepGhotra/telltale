import SwiftUI

/// What is due, by distance and by time. The distance comes from the car.
struct ServiceView: View {
    @State private var list: Maintenance?
    @State private var problem: String?
    @State private var editing: Service?

    var body: some View {
        NavigationStack {
            List {
                if let problem { Text(problem).foregroundStyle(.red) }
                if let list {
                    Section {
                        ForEach(list.services, id: \.item) { service in
                            Button { editing = service } label: { ServiceRow(service: service, odometer: list.odometerKm) }
                                .foregroundStyle(.primary)
                        }
                    } header: {
                        if let km = list.odometerKm { Text("Odometer: \(distance(km))") }
                    } footer: {
                        Text("Intervals follow Volkswagen's US schedule for the Jetta. Tire rotation is a common recommendation. Your maintenance booklet may differ, and cold weather, short trips and dust call for earlier service. Tap an item to change its interval.")
                    }
                }
            }
            .overlay {
                if list == nil, problem == nil {
                    ContentUnavailableView("No car yet", systemImage: "wrench.and.screwdriver", description: Text("Connect to your car once. Its odometer is read each time you connect."))
                }
            }
            .navigationTitle("Service")
            .onAppear(perform: load)
            .refreshable { load() }
            .sheet(item: $editing, onDismiss: load) { service in
                if let list { ServiceForm(car: list.car, service: service, odometer: list.odometerKm) }
            }
        }
    }

    private func load() {
        do {
            list = try History.open(database: Database.path).maintenance(now: Date.now.timeIntervalSince1970)
            problem = nil
        } catch {
            problem = error.localizedDescription
        }
    }
}

extension Service: Identifiable {
    public var id: String { item }
}

private func distance(_ km: Double) -> String { "\(number(km)) km" }

private func day(_ timestamp: Double) -> String {
    Date(timeIntervalSince1970: timestamp).formatted(date: .abbreviated, time: .omitted)
}

private struct ServiceRow: View {
    let service: Service
    let odometer: Double?

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(service.item).font(.headline)
                Spacer()
                Text(label.text).font(.subheadline.bold()).foregroundStyle(label.color)
            }
            Text(detail).font(.subheadline).foregroundStyle(.secondary)
        }
    }

    private var label: (text: String, color: Color) {
        switch service.due {
        case .overdue: ("Overdue", .red)
        case .soon: ("Due soon", .orange)
        case .unknown: ("Not entered", .secondary)
        case .later: ("OK", .green)
        }
    }

    private var detail: String {
        guard service.due != .unknown else { return "Tap to enter when it was last done." }
        var due: [String] = []
        if let km = service.dueKm {
            if let odometer {
                let left = km - odometer
                due.append(left >= 0 ? "in \(distance(left))" : "\(distance(-left)) ago")
            } else {
                due.append("at \(distance(km))")
            }
        }
        if let ts = service.dueTs { due.append(day(ts)) }
        return "Due " + due.joined(separator: " or ")
    }
}

private struct ServiceForm: View {
    let car: Int64
    let service: Service
    let odometer: Double?

    @Environment(\.dismiss) private var dismiss
    @State private var date = Date.now
    @State private var km: Double?
    @State private var everyKm: Double?
    @State private var everyMonths: Double?
    @State private var problem: String?

    var body: some View {
        NavigationStack {
            Form {
                if let problem { Text(problem).foregroundStyle(.red) }
                Section {
                    DatePicker("Date", selection: $date, in: ...Date.now, displayedComponents: .date)
                    field("Odometer, km", $km)
                    Button("Save as done") {
                        change { try $0.addService(car: car, item: service.item, ts: date.timeIntervalSince1970, km: km) }
                    }
                } header: {
                    Text("Done on")
                } footer: {
                    Text("Leave the odometer empty if you do not know it. Then only the time counts.")
                }
                Section("Interval, whichever comes first") {
                    field("Every km", $everyKm)
                    field("Every months", $everyMonths)
                    Button("Save interval") {
                        change { try $0.setInterval(car: car, item: service.item, km: everyKm, months: everyMonths) }
                    }
                    .disabled(!valid)
                }
                if let last = service.lastTs {
                    Section("Last entry") {
                        LabeledContent(day(last), value: service.lastKm.map(distance) ?? "distance not known")
                        Button("Remove this entry", role: .destructive) {
                            change { try $0.undoService(car: car, item: service.item) }
                        }
                    }
                }
            }
            .navigationTitle(service.item)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Close") { dismiss() } } }
            .onAppear {
                km = odometer?.rounded()
                everyKm = service.everyKm
                everyMonths = service.everyMonths
            }
            // Today's distance is wrong for a service in the past.
            .onChange(of: date) { _, date in
                km = Calendar.current.isDateInToday(date) ? odometer?.rounded() : nil
            }
        }
    }

    private var valid: Bool {
        let given = [everyKm, everyMonths].compactMap { $0 }
        return !given.isEmpty && given.allSatisfy { $0 > 0 }
    }

    private func field(_ title: String, _ value: Binding<Double?>) -> some View {
        LabeledContent(title) {
            TextField("none", value: value, format: .number.precision(.fractionLength(0)))
                .keyboardType(.numberPad)
                .multilineTextAlignment(.trailing)
        }
    }

    private func change(_ work: (History) throws -> Void) {
        do {
            try work(History.open(database: Database.path))
            dismiss()
        } catch {
            problem = error.localizedDescription
        }
    }
}
