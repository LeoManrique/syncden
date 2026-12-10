import Foundation

/// One load at a time, for the list stores that reload on every push event.
///
/// A request that arrives while a load is in flight is folded into a single
/// trailing run (a foreground request wins over a silent one), and loads never
/// overlap. Main-actor isolated. The runner reports failures through the
/// store's own flags.
@MainActor
public final class ReloadChain {
    public typealias Run = @MainActor (_ silent: Bool) async -> Void

    private let run: Run
    private var inFlight: Task<Void, Never>?
    /// The merged silentness of the requests folded into the trailing run;
    /// `nil` when none is queued.
    private var trailingSilent: Bool?

    public init(run: @escaping Run) {
        self.run = run
    }

    /// Returns once the chain is idle again, so a caller that awaits it sees
    /// its own request applied (possibly by the trailing run).
    public func request(silent: Bool) async {
        if let task = inFlight {
            trailingSilent = silent && (trailingSilent ?? true)
            await task.value
            return
        }
        let task = Task { await self.drain(silent: silent) }
        inFlight = task
        await task.value
    }

    private func drain(silent: Bool) async {
        var current = silent
        while true {
            await run(current)
            guard let next = trailingSilent else { break }
            trailingSilent = nil
            current = next
        }
        inFlight = nil
    }
}
