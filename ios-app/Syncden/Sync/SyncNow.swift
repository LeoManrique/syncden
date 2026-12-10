import BackgroundTasks
import Observation
import SyncdenKit

/// "Sync now": every folder gets a pass at the tap, and a continued task
/// keeps the core until the sync settles, after the app leaves too. When iOS
/// refuses the task, the passes still run while the app stays open.
@Observable
final class SyncNow {
    /// The continued tasks' prefix; each tap's task is this plus its own
    /// suffix, under the `app.syncden.sync-now.*` the Info.plist permits.
    static let idPrefix = "app.syncden.sync-now"

    /// How long one keeps going at most.
    private static let keepAtMost: Duration = .seconds(60 * 60)

    /// How often the progress is reported. iOS expires a continued task
    /// whose progress has not moved for about 30 s.
    private static let heartbeat: Duration = .seconds(1)

    /// Progress units per transfer: one per heartbeat over `keepAtMost`, so
    /// the progress moves on every heartbeat even within one transfer.
    private static let unitsPerTransfer = 3600

    /// Whether a task is running, or asked for and not launched yet.
    var running: Bool { tasks > 0 || submitted }
    private var tasks = 0
    private var submitted = false
    /// Uploads and downloads completed since the last task began.
    private var transferred = 0

    private let run: SyncRun
    private let queue: QueueStore

    init(run: SyncRun, queue: QueueStore, bus: EventBus) {
        self.run = run
        self.queue = queue
        for kind in [EventKind.uploadCompleted, EventKind.downloadCompleted] {
            bus.subscribe(kind) { [weak self] _ in
                guard let self, self.running else { return }
                self.transferred += 1
            }
        }
    }

    /// The tap.
    func start() {
        Task { await run.passOnEveryFolder() }
        guard !running else { return }
        let id = "\(Self.idPrefix).\(UUID().uuidString)"
        let registered = BGTaskScheduler.shared.register(forTaskWithIdentifier: id, using: .main) { task in
            self.launched(task)
        }
        guard registered else {
            Log.warn("sync now not kept going in the background: \(id) is not permitted")
            return
        }
        let request = BGContinuedProcessingTaskRequest(
            identifier: id,
            title: PhoneCopy.syncNowTitle,
            subtitle: PhoneCopy.syncNowChecking
        )
        request.strategy = .fail
        submitted = true
        do {
            try BGTaskScheduler.shared.submit(request)
        } catch {
            submitted = false
            Log.warn("sync now not kept going in the background: \(error)")
        }
    }

    private func launched(_ task: BGTask) {
        submitted = false
        guard let continued = task as? BGContinuedProcessingTask else {
            task.setTaskCompleted(success: false)
            return
        }
        Log.info("sync now launched")
        tasks += 1
        transferred = 0
        let system = SystemTask(task: task)
        let reporting = Task { await report(to: continued) }
        let work = Task {
            // The tap already asked every folder for a pass.
            await run.finish(system, holding: .syncNow, askForPasses: false, within: Self.keepAtMost) {
                reporting.cancel()
                continued.progress.completedUnitCount = continued.progress.totalUnitCount
            }
            tasks -= 1
        }
        continued.expirationHandler = { @Sendable in
            reporting.cancel()
            system.expire(work)
        }
    }

    /// Report the task's progress every heartbeat until it is cancelled: the
    /// transfers done out of done plus queued plus one for settling, with the
    /// unit in hand creeping forward a step per heartbeat.
    private func report(to task: BGContinuedProcessingTask) async {
        var lastDone = -1
        var creep = 0
        while !Task.isCancelled {
            let done = transferred
            let total = done + queue.totalQueued
            if done == lastDone {
                creep = min(creep + 1, Self.unitsPerTransfer - 1)
            } else {
                lastDone = done
                creep = 0
            }
            task.progress.totalUnitCount = Int64((total + 1) * Self.unitsPerTransfer)
            task.progress.completedUnitCount = Int64(done * Self.unitsPerTransfer + creep)
            let subtitle = total == 0 ? PhoneCopy.syncNowChecking : PhoneCopy.syncNowProgress(done: done, total: total)
            task.updateTitle(PhoneCopy.syncNowTitle, subtitle: subtitle)
            try? await Task.sleep(for: Self.heartbeat)
        }
    }
}
