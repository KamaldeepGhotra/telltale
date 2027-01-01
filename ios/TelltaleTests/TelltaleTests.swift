import XCTest
@testable import Telltale

/// Plays an adapter that answers from a script and then loses the connection.
private final class FakeLink: AdapterLink {
    var onReady: () -> Void = {}
    var onBytes: (Data) -> Void = { _ in }
    var onLost: (String) -> Void = { _ in }
    var sent: [String] = []
    var closed = false
    var reply: (String) -> String? = { _ in nil }

    /// Stays silent until `appear`, like an adapter that is out of reach.
    var waits = false

    func open() { if !waits { DispatchQueue.main.async { self.onReady() } } }
    func appear() {
        waits = false
        onReady()
    }
    func close() { closed = true }
    func send(_ bytes: Data) {
        let line = String(decoding: bytes, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
        sent.append(line)
        guard let reply = reply(line) else { return onLost("lost") }
        // One byte at a time, to be harder than Bluetooth.
        for byte in "\(reply)\r\r>".utf8 { onBytes(Data([byte])) }
    }
}

@MainActor
final class TelltaleTests: XCTestCase {
    private var database = ""

    override func setUp() async throws {
        database = FileManager.default.temporaryDirectory.appending(path: "\(UUID()).sqlite").path()
    }

    private func wait(_ what: String, until done: () -> Bool) async throws {
        for _ in 0..<500 where !done() { try await Task.sleep(for: .milliseconds(20)) }
        XCTAssertTrue(done(), what)
    }

    /// Enough of a running car for the recorder to start a trip.
    private func car(_ line: String) -> String? {
        switch line {
        case "ATZ": "ELM327 v2.3"
        case "ATDPN": "6"
        case "ATRV": "14.1V"
        case _ where line.hasPrefix("AT"): "OK"
        case "0100": "410008180000" // coolant, engine speed, vehicle speed
        case "0101": "410100000000"
        case "0105": "410582"
        case "010C": "410C0BC4"
        case "010D": "410D32"
        case "03": "4300"
        case "07": "47010301"
        case "0902": "014\r0:49020153494D\r1:554C415445444A\r2:45545441303031"
        default: "NO DATA"
        }
    }

    func testADriveIsShownLiveAndSaved() async throws {
        let link = FakeLink()
        link.reply = car
        let drive = Drive(database: database)
        var shown: [Live] = []
        drive.onLive = { shown.append($0) }
        drive.start(over: link)
        try await wait("live values") { drive.live.speedKmh == 50 && drive.live.coolantC == 90 }
        XCTAssertEqual(drive.live.rpm, 753)
        drive.stop()
        try await wait("saved") { !drive.active }
        XCTAssertNil(drive.problem)
        XCTAssertNil(drive.live.speedKmh, "an old speed must not look current")
        XCTAssertTrue(shown.contains { $0.coolantC == 90 })
        XCTAssertEqual(shown.last?.state, .ended, "the gauges must learn that the drive is over")
        XCTAssertNil(shown.last?.coolantC)
        XCTAssertTrue(link.closed)

        let history = try History.open(database: database)
        XCTAssertNotNil(try history.trips().first?.endTs)
        XCTAssertEqual(try history.health()?.codes.map(\.code), ["P0301"])
        XCTAssertEqual(drive.verdict?.hasPrefix("Last drive:"), true)
    }

    func testAGaugeShowsNothingRatherThanAnOldValue() {
        var live = Live(state: .running, speedKmh: 3, rpm: 750, coolantC: 90, voltage: 14, longTrimPct: 0, boostBar: -0.6, problem: nil)
        XCTAssertEqual(live.value(of: .boost), -0.6)
        XCTAssertNil(live.value(of: .torque), "never received")
        // Start-stop switched the engine off. Only the engine speed is still asked for.
        live.state = .paused
        XCTAssertNil(live.value(of: .boost))
        XCTAssertNil(live.value(of: .speed))
        XCTAssertEqual(live.value(of: .rpm), 750)
        XCTAssertEqual(live.value(of: .coolant), 90, "changes slowly")
    }

    func testAnOverheatingEngineIsReportedOnceWhileDriving() async throws {
        let link = FakeLink()
        // 120 °C
        link.reply = { [unowned self] line in line == "0105" ? "4105A0" : self.car(line) }
        let drive = Drive(database: database)
        var told: [String] = []
        drive.onWarning = { told.append($0.title) }
        drive.start(over: link)
        for _ in 0..<1000 where told.isEmpty { try await Task.sleep(for: .milliseconds(20)) }
        // Time for a second, wrong one.
        try await Task.sleep(for: .seconds(1))
        XCTAssertEqual(told, ["The engine is too hot"])
        drive.stop()
        try await wait("saved") { !drive.active }
    }

    func testTheChosenGaugesAreRemembered() throws {
        let defaults = try XCTUnwrap(UserDefaults(suiteName: "\(UUID())"))
        XCTAssertEqual(GaugeChoice.load(from: defaults), GaugeChoice(left: .coolant, right: .boost, look: .ring))
        let choice = GaugeChoice(left: .torque, right: .power, look: .needle)
        choice.save(to: defaults)
        XCTAssertEqual(GaugeChoice.load(from: defaults), choice)
    }

    func testALostConnectionIsExplainedAndTheTripIsKept() async throws {
        let link = FakeLink()
        let drive = Drive(database: database)
        link.reply = { [unowned self, unowned drive] line in drive.live.speedKmh == nil ? self.car(line) : nil }
        drive.start(over: link)
        try await wait("ended") { !drive.active }
        XCTAssertEqual(drive.problem, "lost")
        XCTAssertEqual(try History.open(database: database).trips().count, 1)
    }

    func testAScanEndsWithAReport() async throws {
        let link = FakeLink()
        // Ignition on, engine off: nothing to measure, so the scan is short.
        link.reply = { [unowned self] line in ["010C": "410C0000", "010D": "410D00"][line] ?? self.car(line) }
        let scan = CarScan(database: database)
        scan.start(over: link)
        try await wait("asks for the engine") { scan.step == .engineOff }
        scan.measureNow()
        try await wait("ended") { !scan.active }
        XCTAssertNil(scan.problem)
        XCTAssertTrue(link.closed)
        XCTAssertFalse(link.sent.contains("04"), "a scan must never clear codes")
        let report = try XCTUnwrap(scan.report)
        let findings = try History.open(database: database).findings(scan: report)
        XCTAssertTrue(findings.contains { $0.code == "P0301" && $0.level == .watch })
        XCTAssertTrue(findings.contains { $0.area == "Live check" && $0.level == .notTested })
    }

    func testAScanThatLosesTheAdapterSavesNothing() async throws {
        let link = FakeLink()
        link.reply = { [unowned self] line in line == "07" ? nil : self.car(line) }
        let scan = CarScan(database: database)
        scan.start(over: link)
        try await wait("ended") { !scan.active }
        XCTAssertEqual(scan.problem, "lost")
        XCTAssertNil(scan.report)
        XCTAssertTrue(try History.open(database: database).scans().isEmpty)
    }

    func testStoppingBeforeTheAdapterIsFoundEndsCleanly() {
        final class Silent: AdapterLink {
            var onReady: () -> Void = {}
            var onBytes: (Data) -> Void = { _ in }
            var onLost: (String) -> Void = { _ in }
            func open() {}
            func send(_ bytes: Data) {}
            func close() {}
        }
        let drive = Drive(database: database)
        drive.start(over: Silent())
        XCTAssertTrue(drive.active)
        drive.stop()
        XCTAssertFalse(drive.active)
    }

    /// An automatic recorder whose adapter appears when the test says so.
    private final class Garage {
        var links: [(link: FakeLink, delay: TimeInterval)] = []
        var told: [String] = []
        let defaults = UserDefaults(suiteName: "test-\(UUID())")!
    }

    private func automatic(_ drive: Drive, _ garage: Garage) -> AutoRecord {
        garage.defaults.set(UUID().uuidString, forKey: AutoRecord.adapterKey)
        let auto = AutoRecord(drive: drive, defaults: garage.defaults, notify: { title, _ in garage.told.append(title) }) { _, delay in
            let link = FakeLink()
            link.waits = true
            garage.links.append((link, delay))
            return link
        }
        auto.set(true)
        return auto
    }

    func testADriveIsRecordedWithoutTouchingThePhone() async throws {
        let (drive, garage) = (Drive(database: database), Garage())
        let auto = automatic(drive, garage)
        XCTAssertTrue(auto.waiting)
        XCTAssertFalse(drive.active, "waiting must not look like recording")

        let link = garage.links[0].link
        link.reply = { [unowned self, unowned drive] line in drive.live.speedKmh == nil ? self.car(line) : nil }
        link.appear()
        try await wait("ended") { !drive.active && auto.waiting }
        XCTAssertEqual(garage.told, ["Recording this drive", "Drive saved"])
        XCTAssertEqual(try History.open(database: database).trips().count, 1)
        XCTAssertTrue(link.closed)
        XCTAssertEqual(garage.links.map(\.delay), [0, 5], "a broken connection is taken up again at once")
    }

    func testAParkedCarIsLeftAloneQuietly() async throws {
        let (drive, garage) = (Drive(database: database), Garage())
        let auto = automatic(drive, garage)
        // The adapter answers, the car sleeps.
        let link = garage.links[0].link
        link.reply = { [unowned self] line in line.hasPrefix("AT") ? self.car(line) : "NO DATA" }
        link.appear()
        try await wait("waits again") { garage.links.count == 2 }
        XCTAssertTrue(link.closed)
        XCTAssertNil(drive.problem)
        XCTAssertNil(auto.problem)
        XCTAssertTrue(garage.told.isEmpty)
        XCTAssertEqual(garage.links[1].delay, Pace.short)
    }

    func testAutomaticRecordingMakesRoomForAScanAndCanBeTurnedOff() {
        let (drive, garage) = (Drive(database: database), Garage())
        let auto = automatic(drive, garage)
        auto.scanChanged(active: true)
        XCTAssertTrue(garage.links[0].link.closed)
        auto.appOpened()
        XCTAssertFalse(auto.waiting)
        auto.scanChanged(active: false)
        XCTAssertTrue(auto.waiting)
        auto.set(false)
        XCTAssertFalse(auto.waiting)
        XCTAssertTrue(garage.links.allSatisfy(\.link.closed))
        auto.appOpened()
        XCTAssertFalse(auto.waiting)
    }

    func testTheAdapterMayFallAsleepNextToThePhone() {
        var pace = Pace()
        var now = Date(timeIntervalSince1970: 1_800_000_000)
        var tries = 0
        while case let delay = pace.next(after: .engineOff, now: now), delay == Pace.short {
            now += delay + 3
            tries += 1
        }
        XCTAssertTrue((13...16).contains(tries), "\(tries)")
        XCTAssertGreaterThan(Pace.long, 30 * 60, "the adapter sleeps after 20 to 30 minutes")
        now += Pace.long
        XCTAssertEqual(pace.next(after: .engineOff, now: now), Pace.long, "still parked next to the phone")
        // Back after work: the engine starts within the next minutes.
        now += 8 * 3600
        XCTAssertEqual(pace.next(after: .engineOff, now: now), Pace.short)
    }

    func testADriveStoppedByHandIsNotStartedAgainAtOnce() {
        var pace = Pace()
        let now = Date(timeIntervalSince1970: 1_800_000_000)
        XCTAssertEqual(pace.next(after: .stoppedByHand, now: now), Pace.long)
        XCTAssertTrue(pace.stoppedByHand(now: now + 60))
        XCTAssertFalse(pace.stoppedByHand(now: now + Pace.long))
    }

    func testAReminderComesAMonthAheadAndOnlyOnce() {
        let now = Date(timeIntervalSince1970: 1_800_000_000)
        let day = 86_400.0
        func service(_ due: Due, inDays days: Double) -> Service {
            Service(item: "Oil", everyKm: nil, everyMonths: 12, standardKm: nil, standardMonths: 12,
                    lastTs: due == .unknown ? nil : now.timeIntervalSince1970 - 300 * day, lastKm: nil, dueTs: nil, dueKm: nil,
                    expectedTs: now.timeIntervalSince1970 + days * day, due: due)
        }
        let later = Reminders.plan(service(.later, inDays: 100), now: now, told: nil)
        XCTAssertEqual(later!.date.timeIntervalSince(now) / day, 70, accuracy: 1.1)
        let soon = Reminders.plan(service(.soon, inDays: 10), now: now, told: nil)
        XCTAssertLessThanOrEqual(soon!.date.timeIntervalSince(now), day * 1.05)
        // It appeared yesterday, so it does not come again for this round.
        XCTAssertNil(Reminders.plan(service(.soon, inDays: 10), now: now, told: now.timeIntervalSince1970 - day))
        // A reminder from before the last service does not count.
        XCTAssertNotNil(Reminders.plan(service(.soon, inDays: 10), now: now, told: now.timeIntervalSince1970 - 400 * day))
        XCTAssertNil(Reminders.plan(service(.unknown, inDays: 10), now: now, told: nil), "blank items never remind")
    }

    func testEveryCodeHasAReadableExplanation() {
        XCTAssertGreaterThan(CodeText.all.count, 40)
        for (code, text) in CodeText.all {
            XCTAssertNotNil(code.wholeMatch(of: /[PU][0-3][0-9A-F]{3}/), code)
            XCTAssertFalse(text.title.isEmpty || text.meaning.isEmpty, code)
        }
        XCTAssertEqual(CodeText.title("P0301"), "Misfire in cylinder 1")
        for code in ["P2432", "C0035", "B0001", "U0121", "P1101"] {
            XCTAssertFalse(CodeText.title(code).contains("no description"), code)
        }
        // Not in any list, and still not just a code.
        XCTAssertEqual(CodeText.title("P17FF"), "Fault in the transmission (no description available)")
    }

    func testVWNumbersBecomeEnglishWhereTheyAreKnown() {
        func entry(_ number: Int, _ module: String, _ state: String = "not confirmed") -> Finding {
            Finding(area: "", level: .watch, title: "Entry from the \(module), \(state)", evidence: "", causes: "x", checkFirst: "x", code: "VW \(number)")
        }
        let list = [entry(10592, "engine"), entry(8172, "engine"), entry(4201, "engine"), entry(22984, "transmission")].readable
        XCTAssertEqual(list.map(\.headline), ["Misfire in cylinder 2", "Shift lock signal not plausible", "2 unconfirmed entries without a known meaning"])
        XCTAssertEqual(list[0].reference, "P0302 (VW 10592, engine, not confirmed)")
        XCTAssertEqual(list[2].reference, "VW 8172, VW 4201")
        // The same number from another control unit means something else, and a real fault keeps its own line.
        XCTAssertEqual(entry(10592, "transmission").translated.code, "VW 10592")
        XCTAssertEqual([entry(8172, "engine", "active"), entry(4201, "engine", "active")].readable.count, 2)
    }

    func testAFindingIsEnglishAndKeepsItsCode() {
        func finding(_ title: String, _ code: String?) -> Finding {
            Finding(area: "", level: .watch, title: title, evidence: "", causes: "", checkFirst: "", code: code)
        }
        let standard = finding("P0301 (stored)", "P0301")
        XCTAssertEqual(standard.headline, "Misfire in cylinder 1")
        XCTAssertEqual(standard.reference, "P0301 (stored)")
        let own = finding("Note from the engine, not confirmed", "VW 17234")
        XCTAssertEqual(own.headline, "Note from the engine, not confirmed")
        XCTAssertEqual(own.reference, "VW 17234")
        XCTAssertNil(finding("The idle is steady", nil).reference)
    }

    func testFuelUseLeavesOutWhatWasNotMeasured() {
        func drive(_ km: Double, _ litres: Double?) -> DriveSummary { DriveSummary(ts: 0, kind: .town, km: km, litres: litres) }
        XCTAssertEqual([drive(10, 0.5), drive(30, 2.5), drive(50, nil)].per100Km, 7.5)
        XCTAssertNil(drive(0.2, 0.1).per100Km, "too short to say anything")
        XCTAssertNil([DriveSummary]().per100Km)
    }

    func testWearStartsLearningWithTheFirstDriveAndCanStartAgain() async throws {
        let history = try History.open(database: database)
        XCTAssertNil(try history.wear(), "no car yet")
        XCTAssertFalse(try history.learnAgain(now: 1))

        let link = FakeLink()
        link.reply = car
        let drive = Drive(database: database)
        drive.start(over: link)
        try await wait("live values") { drive.live.speedKmh == 50 }
        drive.stop()
        try await wait("saved") { !drive.active }
        XCTAssertNil(try XCTUnwrap(history.wear()).since)
        XCTAssertTrue(try history.learnAgain(now: 5))
        XCTAssertEqual(try history.wear()?.since, 5)
        XCTAssertEqual(try history.trips().count, 1)
    }

    func testThinningAChartKeepsSpikes() {
        var points = (0..<10_000).map { Point(ts: Double($0), value: 1) }
        points[4321].value = 99
        let thinned = thin(points)
        XCTAssertLessThanOrEqual(thinned.count, 400)
        XCTAssertTrue(thinned.contains { $0.value == 99 })
        XCTAssertTrue(zip(thinned, thinned.dropFirst()).allSatisfy { $0.ts < $1.ts })
    }

    func testDrivesAreLeftOutOfBackups() throws {
        let folder = URL(filePath: Database.path).deletingLastPathComponent()
        XCTAssertEqual(try folder.resourceValues(forKeys: [.isExcludedFromBackupKey]).isExcludedFromBackup, true)
    }
}
