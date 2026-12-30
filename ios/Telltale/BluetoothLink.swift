import CoreBluetooth

/// Talks to the Vgate adapter over Bluetooth Low Energy.
final class BluetoothLink: NSObject, AdapterLink {
    var onReady: () -> Void = {}
    var onBytes: (Data) -> Void = { _ in }
    var onLost: (String) -> Void = { _ in }

    // Recorded from the real adapter, see docs/SUPPORTED_PIDS.md.
    private let service = CBUUID(string: "18F0")
    private let replies = CBUUID(string: "2AF0")
    private let commands = CBUUID(string: "2AF1")
    private let limit: TimeInterval = 20

    private var central: CBCentralManager?
    private var adapter: CBPeripheral?
    private var writer: CBCharacteristic?
    private var ready = false
    private var finished = false

    func open() {
        // Asks for permission the first time. Work continues in centralManagerDidUpdateState.
        central = CBCentralManager(delegate: self, queue: .main)
    }

    /// The time limit starts here, so that answering the permission question does not count.
    private func search() {
        central?.scanForPeripherals(withServices: [service])
        DispatchQueue.main.asyncAfter(deadline: .now() + limit) { [weak self] in
            guard let self, !self.ready else { return }
            self.fail("Adapter not found. Check that it is plugged in, the ignition is on, and no other app is using it.")
        }
    }

    func send(_ bytes: Data) {
        guard let adapter, let writer else { return }
        adapter.writeValue(bytes, for: writer, type: .withResponse)
    }

    func close() {
        finished = true
        central?.stopScan()
        // The adapter accepts one connection at a time, so free it for other apps.
        if let adapter { central?.cancelPeripheralConnection(adapter) }
    }

    private func fail(_ reason: String) {
        guard !finished else { return }
        close()
        onLost(reason)
    }
}

extension BluetoothLink: CBCentralManagerDelegate {
    func centralManagerDidUpdateState(_ central: CBCentralManager) {
        switch central.state {
        case .poweredOn: search()
        case .poweredOff: fail("Bluetooth is off. Turn it on and try again.")
        case .unauthorized: fail("Telltale may not use Bluetooth. Allow it in Settings > Apps > Telltale.")
        case .unsupported: fail("This device has no Bluetooth Low Energy.")
        default: break // Still starting up.
        }
    }

    func centralManager(_ central: CBCentralManager, didDiscover peripheral: CBPeripheral,
                        advertisementData: [String: Any], rssi: NSNumber) {
        guard adapter == nil, !finished else { return }
        central.stopScan()
        adapter = peripheral
        peripheral.delegate = self
        central.connect(peripheral)
    }

    func centralManager(_ central: CBCentralManager, didConnect peripheral: CBPeripheral) {
        peripheral.discoverServices([service])
    }

    func centralManager(_ central: CBCentralManager, didFailToConnect peripheral: CBPeripheral, error: Error?) {
        fail("Could not connect to the adapter.")
    }

    func centralManager(_ central: CBCentralManager, didDisconnectPeripheral peripheral: CBPeripheral, error: Error?) {
        fail("The connection to the adapter was lost.")
    }
}

extension BluetoothLink: CBPeripheralDelegate {
    func peripheral(_ peripheral: CBPeripheral, didDiscoverServices error: Error?) {
        guard let found = peripheral.services?.first(where: { $0.uuid == service }) else {
            return fail("This is not a supported adapter.")
        }
        peripheral.discoverCharacteristics([replies, commands], for: found)
    }

    func peripheral(_ peripheral: CBPeripheral, didDiscoverCharacteristicsFor service: CBService, error: Error?) {
        let all = service.characteristics ?? []
        guard let reader = all.first(where: { $0.uuid == replies && $0.properties.contains(.notify) }),
              let writer = all.first(where: { $0.uuid == commands && $0.properties.contains(.write) })
        else { return fail("This is not a supported adapter.") }
        self.writer = writer
        peripheral.setNotifyValue(true, for: reader)
    }

    /// Only now can replies arrive, so only now is it safe to ask something.
    func peripheral(_ peripheral: CBPeripheral, didUpdateNotificationStateFor characteristic: CBCharacteristic, error: Error?) {
        guard error == nil, characteristic.isNotifying else {
            return fail("The adapter refused to send replies.")
        }
        guard !ready, !finished else { return }
        ready = true
        onReady()
    }

    func peripheral(_ peripheral: CBPeripheral, didUpdateValueFor characteristic: CBCharacteristic, error: Error?) {
        if let bytes = characteristic.value { onBytes(bytes) }
    }

    func peripheral(_ peripheral: CBPeripheral, didWriteValueFor characteristic: CBCharacteristic, error: Error?) {
        if error != nil { fail("Could not send to the adapter.") }
    }
}
