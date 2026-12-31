import SwiftUI

/// What is due, by distance and by time. The distance comes from the car.
struct ServiceView: View {
    @State private var list: Maintenance?
    @State private var problem: String?
    @State private var editing: Service?
    @AppStorage(Reminders.key) private var remind = false
    @State private var refused = false

    var body: some View {
        NavigationStack {
            List {
                if let problem { Text(problem).foregroundStyle(.red) }
                if let list {
                    let known = list.services.filter { $0.due != .unknown }
                    let blank = list.services.filter { $0.due == .unknown }
                    if let km = list.odometerKm { LabeledContent("Odometer", value: distance(km)) }
                    if !known.isEmpty { Section("Tracked") { rows(known, list) } }
                    Section {
                        Toggle("Remind me", isOn: $remind)
                    } footer: {
                        Text(refused ? "Notifications are off for Telltale. Turn them on in Settings > Apps > Telltale." : "A notification about a month before a tracked item is due. The date for distance is estimated from how much you drive.")
                    }
                    Section {
                        rows(blank, list)
                    } header: {
                        if !blank.isEmpty { Text("No record") }
                    } footer: {
                        Text("Intervals follow Volkswagen's US schedule for the Jetta. Tire rotation is a common recommendation. Your maintenance booklet may differ, and cold weather, short trips and dust call for earlier service. Items without a record are fine to leave blank. They never show as due. Tap an item to change its interval or note that it was done.")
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
            .onChange(of: remind) { _, on in
                Task {
                    if on, await !Reminders.ask() {
                        remind = false
                        refused = true
                    } else if on {
                        refused = false
                    }
                    await Reminders.update()
                }
            }
            .sheet(item: $editing, onDismiss: load) { service in
                if let list { ServiceForm(car: list.car, service: service, odometer: list.odometerKm) }
            }
        }
    }

    private func rows(_ services: [Service], _ list: Maintenance) -> some View {
        ForEach(services, id: \.item) { service in
            Button { editing = service } label: { ServiceRow(service: service, odometer: list.odometerKm) }
                .foregroundStyle(.primary)
        }
    }

    private func load() {
        do {
            list = try History.open(database: Database.path).maintenance(now: Date.now.timeIntervalSince1970)
            problem = nil
            Task { await Reminders.update() }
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

private func months(_ count: Double) -> String {
    let years = count / 12
    if years >= 1, years == years.rounded() { return years == 1 ? "1 year" : "\(number(years)) years" }
    return count == 1 ? "1 month" : "\(number(count)) months"
}

private func interval(_ km: Double?, _ time: Double?) -> String {
    [km.map(distance), time.map(months)].compactMap { $0 }.joined(separator: " or ")
}

/// Common choices, from careful to the longest that Volkswagen allows. Any other number can be typed.
private let choices: [String: (km: [Double], months: [Double])] = [
    "Engine oil and filter": ([5_000, 8_000, 10_000, 12_000, 16_000], [3, 6, 12]),
    "Cabin filter": ([15_000, 20_000, 25_000, 32_000], [12, 24]),
    "Engine air filter": ([20_000, 30_000, 50_000, 96_000], [12, 24, 36, 72]),
    "Spark plugs": ([60_000, 80_000, 100_000, 128_000], [48, 72]),
    "Brake fluid": ([], [12, 24, 36]),
    "Automatic transmission fluid": ([60_000, 80_000, 100_000, 128_000], []),
    "Tire rotation": ([8_000, 10_000, 12_000, 16_000], [6, 12]),
    "Inspection": ([16_000, 32_000], [12, 24]),
]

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
        case .unknown: ("", .secondary)
        case .later: ("OK", .green)
        }
    }

    private var detail: String {
        guard service.due != .unknown else { return "Usually every " + interval(service.everyKm, service.everyMonths) }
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
                    Text("A rough date is fine. Leave the odometer empty if you do not know it, and only the time counts. If you do not know either, close this and leave the item blank.")
                }
                Section {
                    pick("Every km", $everyKm, choices[service.item]?.km ?? [], distance)
                    pick("Every months", $everyMonths, choices[service.item]?.months ?? [], months)
                    Button("Save interval") {
                        change { try $0.setInterval(car: car, item: service.item, km: everyKm, months: everyMonths) }
                    }
                    .disabled(!valid)
                } header: {
                    Text("Interval, whichever comes first")
                } footer: {
                    Text("Standard: \(interval(service.standardKm, service.standardMonths)). Tap the arrows for common choices, or type your own. Empty means it does not count.")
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

    /// A number to type, with a menu of common choices.
    private func pick(_ title: String, _ value: Binding<Double?>, _ options: [Double], _ text: @escaping (Double) -> String) -> some View {
        HStack {
            field(title, value)
            Menu {
                ForEach(options, id: \.self) { option in Button(text(option)) { value.wrappedValue = option } }
                Button("Do not count this") { value.wrappedValue = nil }
            } label: {
                Image(systemName: "chevron.up.chevron.down").accessibilityLabel("Common choices")
            }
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
