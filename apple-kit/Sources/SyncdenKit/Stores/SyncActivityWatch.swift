import Foundation
import Observation

/// Whether the core has sync work in hand, for whatever keeps the app
/// running only while it does: a background run, the finish after the app
/// leaves, "Sync now".
///
/// `state` is the core's answer (`GET /api/sync/activity`), read on every
/// resync and replaced by every `sync:activity-changed`; `nil` while no run
/// answers.
@MainActor @Observable
public final class SyncActivityWatch {
    /// How long idle must hold: long enough to cover the moment between a
    /// sync request and the core's push that it is busy.
    public static let idleQuiet: Duration = .seconds(3)

    /// How long stalled must hold: long enough for the core to re-check a
    /// brief network loss.
    public static let stalledQuiet: Duration = .seconds(30)

    public private(set) var state: SyncState? {
        didSet {
            guard state != oldValue else { return }
            changeCount += 1
            wakeWaiters()
        }
    }

    private let client: IPCClient
    private let bus: EventBus
    private let isRunning: @MainActor () -> Bool
    private let idleQuiet: Duration
    private let stalledQuiet: Duration
    /// How many times `state` changed, so a wait that read it can tell a
    /// change that landed before it parked.
    @ObservationIgnored private var changeCount = 0
    /// How many pushes were kept, so a read answered before the latest one
    /// is dropped: every change is pushed, so the push is newer. A push
    /// that landed with no run answering does not count: a read made then
    /// waits for the run, so its answer is the newer one.
    @ObservationIgnored private var pushCount = 0
    /// The settle waits parked until `state` changes.
    @ObservationIgnored private var changeWaiters: [UUID: CheckedContinuation<Void, Never>] = [:]
    /// One read at a time, so a slower earlier answer never lands over a
    /// newer one. Lazy: a stored-property initializer cannot capture `self`.
    @ObservationIgnored private lazy var reads = ReloadChain { [weak self] _ in
        await self?.read()
    }

    /// - Parameter isRunning: whether a run answers calls now; an answer
    ///   that lands once it no longer does is not kept.
    public init(
        client: IPCClient,
        bus: EventBus,
        isRunning: @escaping @MainActor () -> Bool,
        idleQuiet: Duration = SyncActivityWatch.idleQuiet,
        stalledQuiet: Duration = SyncActivityWatch.stalledQuiet
    ) {
        self.client = client
        self.bus = bus
        self.isRunning = isRunning
        self.idleQuiet = idleQuiet
        self.stalledQuiet = stalledQuiet
    }

    /// Subscribe to the feed. Call it before any run starts, so no run's
    /// hello is missed.
    public func start() {
        bus.subscribe(EventBus.resyncEventName) { [weak self] _ in self?.reread() }
        bus.subscribe(.syncActivityChanged) { [weak self] data in
            guard let self else { return }
            guard let activity = decode(SyncActivity.self, data) else {
                self.reread()
                return
            }
            if self.publish(activity.state) { self.pushCount += 1 }
        }
    }

    /// The run is stopping: nothing answers any more.
    public func runStopping() {
        state = nil
    }

    /// Wait until the core has had no sync work it can do: idle for the
    /// idle window, or stalled with the relay out of reach for the stalled
    /// window. Any other answer inside a window starts it again.
    ///
    /// A core that reads stalled when `budget` runs out counts as settled:
    /// nothing can move until the relay answers, and a budget shorter than
    /// the stalled window would otherwise never see it settle.
    ///
    /// - Returns: the state that held for the whole window, `stalled` at
    ///   the deadline, or `nil` when `budget` ran out first with work in hand
    ///   or the caller was cancelled.
    public func settled(within budget: Duration) async -> SyncState? {
        await withTaskGroup(of: SyncState?.self) { group in
            group.addTask { await self.settled() }
            group.addTask {
                try? await Task.sleep(for: budget)
                return await self.stalledAtDeadline()
            }
            let first = await group.next() ?? nil
            group.cancelAll()
            return first
        }
    }

    private func stalledAtDeadline() -> SyncState? {
        !Task.isCancelled && state == .stalled ? .stalled : nil
    }

    private func settled() async -> SyncState? {
        while !Task.isCancelled {
            let seen = changeCount
            guard let held = state, let quiet = quiet(for: held) else {
                await nextChange(after: seen)
                continue
            }
            if await !changes(after: seen, within: quiet) {
                return Task.isCancelled ? nil : held
            }
        }
        return nil
    }

    /// The window a state must hold for; none for a state that is not
    /// settled.
    private func quiet(for state: SyncState) -> Duration? {
        switch state {
        case .idle: idleQuiet
        case .stalled: stalledQuiet
        case .busy: nil
        }
    }

    /// Whether `state` changed after the `seen`th change, before `quiet`
    /// passed.
    private func changes(after seen: Int, within quiet: Duration) async -> Bool {
        await withTaskGroup(of: Bool.self) { group in
            group.addTask {
                await self.nextChange(after: seen)
                return true
            }
            group.addTask {
                try? await Task.sleep(for: quiet)
                return false
            }
            let first = await group.next() ?? false
            group.cancelAll()
            return first
        }
    }

    /// Returns once `state` has changed after the `seen`th change (at once
    /// when it already has), or once the caller is cancelled.
    private func nextChange(after seen: Int) async {
        let id = UUID()
        await withTaskCancellationHandler {
            await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
                if Task.isCancelled || changeCount != seen {
                    continuation.resume()
                    return
                }
                changeWaiters[id] = continuation
            }
        } onCancel: {
            Task { @MainActor in self.wakeWaiter(id) }
        }
    }

    private func wakeWaiters() {
        let waiters = changeWaiters.values
        changeWaiters = [:]
        for waiter in waiters { waiter.resume() }
    }

    private func wakeWaiter(_ id: UUID) {
        changeWaiters.removeValue(forKey: id)?.resume()
    }

    private func reread() {
        Task { await reads.request(silent: true) }
    }

    /// Read the route, unless a push lands first. A read that fails while
    /// a run answers is tried again after `readRetry`, since an idle core
    /// pushes nothing more and a settle wait would hang on the unknown state.
    private func read() async {
        let pushesBefore = pushCount
        do {
            let answer = try await client.getSyncActivity().state
            guard pushCount == pushesBefore else { return }
            publish(answer)
        } catch {
            Log.warn("sync activity read failed: \(error)")
            guard pushCount == pushesBefore else { return }
            publish(nil)
            guard isRunning() else { return }
            Task {
                try? await Task.sleep(for: Self.readRetry)
                if self.isRunning() { self.reread() }
            }
        }
    }

    /// The wait before a failed read is tried again.
    private static let readRetry: Duration = .seconds(1)

    /// A stopping run's last answer is not kept: nothing answers any more.
    ///
    /// - Returns: whether `answer` was kept.
    @discardableResult
    private func publish(_ answer: SyncState?) -> Bool {
        let kept = isRunning()
        state = kept ? answer : nil
        return kept
    }
}
