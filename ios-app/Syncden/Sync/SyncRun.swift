import BackgroundTasks
import os
import SyncdenKit

/// How a stretch of sync ended.
enum SyncOutcome: Equatable {
    /// The core would not start, or the caller was cancelled before it
    /// held, so nothing was held.
    case notHeld
    /// The core settled: nothing left it can do now.
    case settled
    /// The time ran out, or the caller was cancelled, with work still in hand.
    case unsettled
}

/// A task iOS launched, ended exactly once: by the work, or when iOS expires
/// it. `@unchecked Sendable` because `BGTask` is documented thread-safe but
/// not annotated.
nonisolated final class SystemTask: @unchecked Sendable {
    let task: BGTask
    private let ended = OSAllocatedUnfairLock(initialState: false)

    init(task: BGTask) {
        self.task = task
    }

    /// End the task, unless it already ended.
    func completed(_ success: Bool) {
        let first = ended.withLock { ended in
            defer { ended = true }
            return !ended
        }
        if first { task.setTaskCompleted(success: success) }
    }

    /// End the task as expired, and stop `work`, which then lets go of the
    /// core on its own.
    func expire(_ work: Task<Void, Never>) {
        work.cancel()
        completed(false)
    }
}

/// One stretch of sync that something keeps the core for: a background run,
/// "Sync now", the finish after the app leaves. It holds the core, makes sure
/// every folder gets a pass, and waits until the core settles.
struct SyncRun {
    let core: CoreHost
    let client: IPCClient
    let activity: SyncActivityWatch

    /// Hold the core for `holder` and wait up to `budget` for it to settle,
    /// asking a core already running for a pass on each folder when
    /// `askForPasses`. The caller releases the hold unless the outcome is `notHeld`.
    func sync(holding holder: CoreHolder, askForPasses: Bool = true, within budget: Duration) async -> SyncOutcome {
        guard !Task.isCancelled else { return .notHeld }
        switch await core.hold(holder) {
        case .failed, .withdrawn: return .notHeld
        case .joined where askForPasses: await passOnEveryFolder()
        case .joined, .booted: break
        }
        return await activity.settled(within: budget) == nil ? .unsettled : .settled
    }

    /// Sync for `holder` within `budget`, call `synced`, let go of the core
    /// and end `task`. A task iOS expired has already ended; the stop then
    /// runs in the time iOS gives a process that left the screen, if any.
    func finish(
        _ task: SystemTask,
        holding holder: CoreHolder,
        askForPasses: Bool = true,
        within budget: Duration,
        synced: () -> Void = {}
    ) async {
        let outcome = await sync(holding: holder, askForPasses: askForPasses, within: budget)
        Log.info("\(holder) sync: \(outcome)")
        synced()
        if outcome != .notHeld {
            let stretch = BackgroundStretch(name: "Stop the core")
            await core.release(holder)
            stretch.end()
        }
        task.completed(outcome == .settled)
    }

    /// Ask every folder of the running core for a pass: a rescan and a pull
    /// of its remote changes. A paused folder is skipped, other failures are
    /// logged, and cancellation stops before the next folder.
    func passOnEveryFolder() async {
        let folders: [FolderInfo]
        do {
            folders = try await client.getConfig().folders
        } catch {
            Log.warn("sync of the folder list failed: \(error)")
            return
        }
        Log.info("syncing \(folders.count) folder(s)")
        for folder in folders {
            guard !Task.isCancelled else { return }
            do {
                try await client.syncFolder(folderId: folder.id)
            } catch let IPCError.api(status, _) where status == Self.paused {
                Log.info("folder \(folder.id) is paused; not synced")
            } catch {
                Log.warn("sync of \(folder.id) failed: \(error)")
            }
        }
    }

    /// A paused folder: quiet by request, not a failure.
    private static let paused = 409
}
