#if DEBUG
import Foundation
import Network

/// Talks to the car simulator running on this Mac. Development builds only.
final class SimulatorLink: AdapterLink {
    var onReady: () -> Void = {}
    var onBytes: (Data) -> Void = { _ in }
    var onLost: (String) -> Void = { _ in }

    private let connection = NWConnection(host: "127.0.0.1", port: 35000, using: .tcp)
    private var finished = false

    func open() {
        connection.stateUpdateHandler = { [weak self] state in
            switch state {
            case .ready:
                self?.onReady()
                self?.receive()
            case .waiting, .failed:
                self?.fail("The simulator is not running.")
            default: break
            }
        }
        connection.start(queue: .main)
    }

    func send(_ bytes: Data) {
        connection.send(content: bytes, completion: .contentProcessed { _ in })
    }

    func close() {
        finished = true
        connection.cancel()
    }

    private func receive() {
        connection.receive(minimumIncompleteLength: 1, maximumLength: 256) { [weak self] bytes, _, ended, error in
            if let bytes { self?.onBytes(bytes) }
            if ended || error != nil {
                self?.fail("The simulator closed the connection.")
            } else {
                self?.receive()
            }
        }
    }

    private func fail(_ reason: String) {
        guard !finished else { return }
        close()
        onLost(reason)
    }
}
#endif
