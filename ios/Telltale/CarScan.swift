import Foundation
import Observation
import UIKit

/// Connects a link to the Rust scanner and publishes what the Scan screen shows.
@MainActor @Observable
final class CarScan {
    private(set) var step = ScanStep.ended
    private(set) var problem: String?
    private(set) var active = false
    /// The report of the scan that just finished.
    var report: Int64?

    @ObservationIgnored private var link: AdapterLink?
    @ObservationIgnored private var scanner: Scanner?
    private let database: String

    init(database: String = Database.path) {
        self.database = database
    }

    func start(over link: AdapterLink) {
        guard !active else { return }
        active = true
        problem = nil
        report = nil
        step = .connecting
        self.link = link
        // The driver has to see when to press the accelerator.
        UIApplication.shared.isIdleTimerDisabled = true

        link.onReady = { [weak self] in MainActor.assumeIsolated { self?.scan() } }
        link.onBytes = { [weak self] bytes in MainActor.assumeIsolated { self?.scanner?.feed(bytes: bytes) } }
        link.onLost = { [weak self] reason in MainActor.assumeIsolated { self?.lost(reason) } }
        link.open()
    }

        /// Does not wait for a warm, running engine.
    func measureNow() { scanner?.measureNow() }

    /// Ends the scan. Nothing is saved.
    func stop() {
        if let scanner { scanner.stop() } else { finish() }
    }

    private func scan() {
        guard active, scanner == nil else { return }
        let scanner = Scanner.start(database: database)
        self.scanner = scanner
        // nextOutgoing waits, so it needs a thread of its own.
        Thread.detachNewThread { [weak self] in
            while let bytes = scanner.nextOutgoing() {
                DispatchQueue.main.async { MainActor.assumeIsolated { self?.link?.send(bytes) } }
            }
        }
        Task { [weak self] in
            while let self, self.scanner === scanner {
                let state = scanner.state()
                self.step = state.step
                if state.step == .ended {
                    self.problem = self.problem ?? state.problem
                    self.report = state.report
                    return self.finish()
                }
                try? await Task.sleep(for: .milliseconds(150))
            }
        }
    }

    private func lost(_ reason: String) {
        problem = reason
        if let scanner { scanner.disconnected() } else { finish() }
    }

    private func finish() {
        step = .ended
        link?.close()
        link = nil
        scanner = nil
        active = false
        UIApplication.shared.isIdleTimerDisabled = false
    }
}
