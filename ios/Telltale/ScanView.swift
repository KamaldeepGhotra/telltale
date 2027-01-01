import SwiftUI

/// Checks a parked car once and lists earlier reports.
struct ScanView: View {
    let scan: CarScan
    /// The adapter takes one connection at a time.
    let recording: Bool

    @State private var scans: [Scan] = []
    @State private var path: [Int64] = []
    @State private var problem: String?

    var body: some View {
        NavigationStack(path: $path) {
            List {
                Section {
                    if scan.active { progress } else { start }
                } footer: {
                    if !scan.active {
                        Text("Park, put the car in park, and leave the engine running. A warm engine gives the most complete result. The scan only reads. It never clears codes or changes anything.")
                    }
                }
                if let problem = scan.problem ?? problem {
                    Text(problem).foregroundStyle(.red)
                }
                if !scans.isEmpty {
                    Section("Reports") {
                        ForEach(scans, id: \.id) { scan in
                            NavigationLink(value: scan.id) {
                                LabeledContent(scan.car, value: date(scan.ts))
                            }
                        }
                    }
                }
            }
            .navigationTitle("Scan")
            .navigationDestination(for: Int64.self) { ReportView(scan: $0) }
            .onAppear(perform: load)
            .onChange(of: scan.report) { _, report in
                load()
                if let report { path = [report] }
            }
        }
    }

    @ViewBuilder private var start: some View {
        Button { scan.start(over: BluetoothLink()) } label: {
            Text("Scan this car").frame(maxWidth: .infinity)
        }
        .buttonStyle(.borderedProminent)
        .controlSize(.extraLarge)
        .disabled(recording)
        if recording { Text("Stop the recording on the Live screen first.").foregroundStyle(.secondary) }
        #if DEBUG
        Button("Use simulator") { scan.start(over: SimulatorLink()) }.disabled(recording)
        #endif
    }

    @ViewBuilder private var progress: some View {
        VStack(spacing: 12) {
            switch scan.step {
            case .connecting: step("Connecting")
            case .codes: step("Reading trouble codes")
            case let .selfTests(done, total): step("Reading self-tests, \(done) of \(total)")
            case let .warmUp(coolant, needed):
                step("Waiting for a warm engine", "A cold engine cannot be judged fairly. Idling warms it slowly, and only do that outdoors. It is quicker to stop here, drive for 15 minutes and scan again.")
                Text("\(number(coolant)) of \(number(needed)) °C")
                    .font(.system(size: 44, weight: .bold, design: .rounded))
                    .monospacedDigit()
                Button("Scan now anyway") { scan.measureNow() }.buttonStyle(.bordered)
            case .engineOff:
                step("The engine is off", "If start-stop switched it off, press the start-stop button (an A in a circle) to turn that feature off, and make sure the engine runs again.")
                Button("Scan without the engine") { scan.measureNow() }.buttonStyle(.bordered)
            case .idle: step("Measuring at idle", "Leave the accelerator alone.")
            case let .holdRevs(rpm, holding):
                step(holding ? "Good. Keep holding." : "Hold the engine at 2500 rpm", "Stay in park, with your foot on the brake.")
                Text("\(number(rpm)) rpm")
                    .font(.system(size: 60, weight: .bold, design: .rounded))
                    .monospacedDigit()
                    .foregroundStyle(holding ? .green : .primary)
            case .memory: step("Reading the VW fault memory", "Release the accelerator.")
            case .ended: step("Saving")
            }
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical)
        Button("Stop", role: .cancel) { scan.stop() }.frame(maxWidth: .infinity)
    }

    private func step(_ title: String, _ detail: String = "") -> some View {
        VStack(spacing: 8) {
            ProgressView()
            Text(title).font(.title3.bold()).multilineTextAlignment(.center)
            if !detail.isEmpty { Text(detail).foregroundStyle(.secondary) }
        }
    }

    private func load() {
        do {
            scans = try History.open(database: Database.path).scans()
            problem = nil
        } catch {
            problem = error.localizedDescription
        }
    }
}

struct ReportView: View {
    let scan: Int64
    @State private var findings: [Finding] = []
    @State private var comparison: Comparison?
    @State private var problem: String?

    var body: some View {
        List {
            if let problem { Text(problem).foregroundStyle(.red) }
            if let comparison { ComparisonSection(comparison: comparison) }
            ForEach([Level.act, .watch, .notTested, .ok], id: \.self) { level in
                let some = findings.filter { $0.level == level }
                if !some.isEmpty {
                    Section {
                        ForEach(some.indices, id: \.self) { FindingRow(finding: some[$0]) }
                    } header: {
                        Label(level.title, systemImage: level.symbol).foregroundStyle(level.color)
                    }
                }
            }
            Section {} footer: {
                Text("This report lists possible causes, not a diagnosis. It cannot see worn brakes, leaks or noises, and it does not replace a mechanic.")
            }
        }
        .navigationTitle("Report")
        .navigationBarTitleDisplayMode(.inline)
        .onAppear {
            do {
                let history = try History.open(database: Database.path)
                findings = try history.findings(scan: scan).readable
                comparison = try history.compareScan(scan: scan)
            } catch {
                problem = error.localizedDescription
            }
        }
    }
}

private struct ComparisonSection: View {
    let comparison: Comparison

    var body: some View {
        Section("Since the scan of \(date(comparison.since))") {
            if comparison.changes.isEmpty { Text("No findings were added, removed or changed.") }
            ForEach([Change.new, .worse, .better, .gone, .notChecked], id: \.self) { change in
                let (word, color) = label(change)
                let some = comparison.changes.filter { $0.change == change }.map(\.finding).readable
                ForEach(some.indices, id: \.self) { i in
                    LabeledContent(some[i].headline) { Text(word).bold().foregroundStyle(color) }
                }
            }
            ForEach(comparison.measures, id: \.name) { m in
                LabeledContent(m.name, value: "\(text(m.before, m.unit)) before, \(text(m.now, m.unit)) now")
            }
        }
    }

    private func label(_ change: Change) -> (String, Color) {
        switch change {
        case .new: ("New", .red)
        case .worse: ("Worse", .red)
        case .better: ("Better", .green)
        case .gone: ("Gone", .green)
        case .notChecked: ("Not checked", .secondary)
        }
    }

    private func text(_ value: Double, _ unit: String) -> String {
        "\(number(value, digits: unit.isEmpty || unit == "bar" ? 0 : 1)) \(unit)".trimmingCharacters(in: .whitespaces)
    }
}

struct FindingRow: View {
    let finding: Finding

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(finding.area).font(.caption).foregroundStyle(.secondary)
            Text(finding.headline).font(.headline)
            if let code = finding.code, let text = CodeText.all[code] {
                // An unconfirmed entry is no reason to hurry to a workshop.
                Text(finding.isUnconfirmed ? text.meaning : "\(text.meaning) \(text.urgency.label).").font(.subheadline)
            }
            if !finding.evidence.isEmpty { Text(finding.evidence).font(.subheadline) }
            if !finding.causes.isEmpty { Text(finding.causes).font(.subheadline).foregroundStyle(.secondary) }
            if !finding.checkFirst.isEmpty {
                Label(finding.checkFirst, systemImage: "wrench.and.screwdriver").font(.subheadline)
            }
            if let reference = finding.reference {
                Text("Code for a mechanic: \(reference)").font(.footnote.monospaced()).foregroundStyle(.secondary).textSelection(.enabled)
            }
        }
        .padding(.vertical, 2)
    }
}

extension Level {
    var title: String {
        switch self {
        case .act: "Needs attention"
        case .watch: "Keep an eye on"
        case .notTested: "Not tested"
        case .ok: "Looks good"
        }
    }

    var symbol: String {
        switch self {
        case .act: "exclamationmark.triangle.fill"
        case .watch: "eye"
        case .notTested: "questionmark.circle"
        case .ok: "checkmark.circle"
        }
    }

    var color: Color {
        switch self {
        case .act: .red
        case .watch: .orange
        case .notTested: .secondary
        case .ok: .green
        }
    }
}
