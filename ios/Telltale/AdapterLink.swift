import Foundation

/// A connection that carries bytes to and from the adapter. It does not know what they mean.
/// All three handlers are called on the main thread.
protocol AdapterLink: AnyObject {
    var onReady: () -> Void { get set }
    var onBytes: (Data) -> Void { get set }
    /// The connection failed or ended. The text says why, for the screen.
    var onLost: (String) -> Void { get set }

    /// On a link that is already connected, this only calls `onReady` again.
    func open()
    func send(_ bytes: Data)
    func close()
}
