import BackgroundTasks
import Foundation
import SyncdenKit

/// The runs iOS launches while the app is not in front: a short app refresh
/// and a longer processing task. Each holds the core, waits for sync to
/// settle within its budget, and lets go. iOS decides when they run.
final class BackgroundSync {
    static let refreshID = "app.syncden.refresh"
    static let processingID = "app.syncden.sync"

    /// The earliest a run may start after it was asked for.
    private static let period: TimeInterval = 15 * 60

    /// How long a refresh waits for sync to settle, leaving room in iOS's
    /// roughly 30 s for the boot and the stop.
    private static let refreshBudget: Duration = .seconds(10)

    /// How long a processing run waits. iOS ends it sooner once the phone is
    /// used.
    private static let processingBudget: Duration = .seconds(8 * 60)

    private let run: SyncRun

    init(run: SyncRun) {
        self.run = run
    }

    /// Register both launch handlers. iOS requires it before the app
    /// finishes launching. The handlers run on the main queue, where the
    /// work they start lives.
    func register() {
        BGTaskScheduler.shared.register(forTaskWithIdentifier: Self.refreshID, using: .main) { task in
            self.scheduleRefresh()
            self.launched(task, budget: Self.refreshBudget)
        }
        BGTaskScheduler.shared.register(forTaskWithIdentifier: Self.processingID, using: .main) { task in
            self.scheduleProcessing()
            self.launched(task, budget: Self.processingBudget)
        }
    }

    /// Ask iOS for both runs, each replacing the one asked for before. Each
    /// request runs once, so the app asks again as it leaves and each run
    /// asks for its own next one.
    func schedule() {
        scheduleRefresh()
        scheduleProcessing()
    }

    private func scheduleRefresh() {
        let request = BGAppRefreshTaskRequest(identifier: Self.refreshID)
        request.earliestBeginDate = Date(timeIntervalSinceNow: Self.period)
        submit(request)
    }

    private func scheduleProcessing() {
        let request = BGProcessingTaskRequest(identifier: Self.processingID)
        request.requiresNetworkConnectivity = true
        request.earliestBeginDate = Date(timeIntervalSinceNow: Self.period)
        submit(request)
    }

    private func submit(_ request: BGTaskRequest) {
        do {
            try BGTaskScheduler.shared.submit(request)
        } catch {
            Log.warn("background run \(request.identifier) not scheduled: \(error)")
        }
    }

    /// Sync for a launched run, ended early when iOS expires it.
    private func launched(_ task: BGTask, budget: Duration) {
        Log.info("background run \(task.identifier) launched")
        let system = SystemTask(task: task)
        let work = Task { await run.finish(system, holding: .background, within: budget) }
        task.expirationHandler = { @Sendable in system.expire(work) }
    }
}
