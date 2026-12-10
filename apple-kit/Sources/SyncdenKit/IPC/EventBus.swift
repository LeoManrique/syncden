import Foundation

/// Local event bus: fans each daemon event out to every handler registered for
/// its name, each with its own unsubscribe. Main-actor only, since handlers
/// mutate @Observable stores.
@MainActor
public final class EventBus {
    /// Synthetic, payload-less event the feed emits when the stream comes live
    /// or misses events. Stores treat it as "re-pull your snapshot".
    nonisolated public static let resyncEventName = "stream:resync"
    private var handlers: [String: [UUID: (DaemonEvent) -> Void]] = [:]

    public init() {}

    /// Registers a handler for a daemon event kind (the contract vocabulary).
    @discardableResult
    public func subscribe(_ kind: EventKind, _ handler: @escaping (Data) -> Void) -> () -> Void {
        subscribe(kind.rawValue, handler)
    }

    /// Registers a handler for `name` (a daemon kind's wire string, or the
    /// synthetic `resyncEventName`). Returns an unsubscribe closure that removes
    /// just this handler.
    @discardableResult
    public func subscribe(_ name: String, _ handler: @escaping (Data) -> Void) -> () -> Void {
        register(name) { handler($0.payload) }
    }

    /// Registers a handler that receives the whole event, its bus `id`
    /// included: for a store that orders live events against a snapshot's
    /// `head_id`.
    @discardableResult
    public func subscribeEvents(_ kind: EventKind, _ handler: @escaping (DaemonEvent) -> Void) -> () -> Void {
        register(kind.rawValue, handler)
    }

    private func register(_ name: String, _ handler: @escaping (DaemonEvent) -> Void) -> () -> Void {
        let id = UUID()
        handlers[name, default: [:]][id] = handler
        return { [weak self] in self?.handlers[name]?[id] = nil }
    }

    /// Fans one decoded event out to every handler registered for its type.
    public func dispatch(_ event: DaemonEvent) {
        guard let bucket = handlers[event.type] else { return }
        for handler in bucket.values { handler(event) }
    }
}
