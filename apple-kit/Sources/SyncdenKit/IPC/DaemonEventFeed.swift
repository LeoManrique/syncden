import Foundation

/// The consumer half of the daemon's event stream: decodes each frame's
/// envelope and hands the event to `onEvent` on the main actor. The producer
/// is the app's own and delivers frames one at a time, in order.
///
/// Each `daemon:hello` seeds the id baseline. A hello, a gap in the event ids
/// or lost frames request a coalesced `stream:resync`.
public final class DaemonEventFeed: @unchecked Sendable {
    /// The stream's id baseline: the last-seen bus id, and whether it is one
    /// to check gaps against. Any jump past `lastID + 1` after seeding is a
    /// dropped event. 0 is a valid head, hence the separate flag.
    struct IDRun {
        private(set) var lastID: UInt64 = 0
        private var seeded = false

        /// A hello decoded: the head this subscriber attached at.
        mutating func seed(headID: UInt64) {
            lastID = headID
            seeded = true
        }

        /// A stream opened: no baseline until its hello (or its first event).
        mutating func reset() {
            seeded = false
        }

        /// An id-bearing event arrived; `true` when it jumped past the baseline.
        mutating func observe(_ id: UInt64) -> Bool {
            let next = lastID == .max ? lastID : lastID + 1
            let gap = seeded && id > next
            lastID = id
            seeded = true
            return gap
        }
    }

    public typealias Handler = @MainActor @Sendable (DaemonEvent) -> Void

    private let onEvent: Handler
    /// Called on the producer for every hello frame, with its payload or nil
    /// when it did not decode.
    private let onHello: (@Sendable (DaemonHello?) -> Void)?
    /// Touched only by the producer, one frame at a time.
    private var ids = IDRun()
    /// The `stream:resync` coalescer's state, main-actor only: a request emits
    /// at once and opens a `streamResyncWindow`; requests inside it collapse
    /// into one trailing emit.
    @MainActor private var resyncWindowOpen = false
    @MainActor private var resyncPending = false

    public init(onHello: (@Sendable (DaemonHello?) -> Void)? = nil, onEvent: @escaping Handler) {
        self.onHello = onHello
        self.onEvent = onEvent
    }

    /// The last bus id seen: the `Last-Event-ID` the next SSE open sends.
    public var lastID: UInt64 { ids.lastID }

    /// A stream opened: no gap is checked until its hello.
    public func opened() {
        ids.reset()
    }

    /// Frames were dropped before they reached the feed: clears the baseline
    /// and requests a resync.
    public func framesLost() {
        ids.reset()
        requestResync()
    }

    /// One frame: the event envelope `{"id":…,"type":…,"payload":…}` as JSON.
    /// A frame that is not an envelope is dropped.
    public func receive(_ frame: Data) {
        guard
            let object = try? JSONSerialization.jsonObject(with: frame) as? [String: Any],
            let type = object["type"] as? String
        else { return }

        var payload = Data()
        if let value = object["payload"], JSONSerialization.isValidJSONObject(value),
           let encoded = try? JSONSerialization.data(withJSONObject: value) {
            payload = encoded
        }

        if type == EventKind.daemonHello.rawValue {
            hello(payload)
            return
        }

        let id = (object["id"] as? NSNumber)?.uint64Value
        // A jump past the baseline means the daemon dropped events: resync.
        if let id, ids.observe(id) {
            requestResync()
        }
        let event = DaemonEvent(type: type, payload: payload, id: id)
        Task { @MainActor [onEvent] in onEvent(event) }
    }

    /// The stream-opening handshake: seeds the id baseline from the hello's
    /// bus head, passes the hello to `onHello`, then requests a resync.
    private func hello(_ payload: Data) {
        let hello = try? IPCClient.decoder.decode(DaemonHello.self, from: payload)
        if let hello {
            ids.seed(headID: hello.head_id)
            Log.info("event stream live daemon=\(hello.version)")
        } else {
            Log.warn("malformed daemon:hello payload")
        }
        onHello?(hello)
        requestResync()
    }

    /// Requests a payload-less, coalesced `stream:resync` so stores re-pull
    /// their snapshots.
    private func requestResync() {
        Task { @MainActor in self.coalesceResync() }
    }

    @MainActor private func coalesceResync() {
        if resyncWindowOpen {
            resyncPending = true
            return
        }
        resyncWindowOpen = true
        onEvent(DaemonEvent(type: EventBus.resyncEventName, payload: Data()))
        Task { @MainActor in
            try? await Task.sleep(for: .seconds(ContractPolicy.streamResyncWindow))
            resyncWindowOpen = false
            if resyncPending {
                resyncPending = false
                coalesceResync()
            }
        }
    }
}
