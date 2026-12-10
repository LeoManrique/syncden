import Foundation
import SyncdenCore

/// The core's run of this process, through its UniFFI bindings, with its state
/// in `configDir` and its events to `sink`. No watcher is armed (`WatchMode.off`).
/// Start and stop block, so they run in order on a serial queue, off the main thread.
nonisolated final class CoreRuntime: Sendable {
    private let configDir: URL
    private let sink: CoreEventSink
    private let queue = DispatchQueue(label: "app.syncden.core.lifecycle", qos: .userInitiated)

    init(configDir: URL, sink: CoreEventSink) {
        self.configDir = configDir
        self.sink = sink
    }

    /// Boot a run registered as `deviceName`, with each folder at its root
    /// in `folderRoots` (by folder id), unless one is active, and return once
    /// calls can be made.
    ///
    /// - Returns: whether this call booted it.
    /// - Throws: `CoreError.StartFailed` with the whole cause chain.
    func start(deviceName: String, folderRoots: [String: String]) async throws -> Bool {
        try await withCheckedThrowingContinuation { (done: CheckedContinuation<Bool, any Error>) in
            queue.async { [configDir, sink] in
                guard !SyncdenCore.isRunning() else {
                    done.resume(returning: false)
                    return
                }
                let config = CoreConfig(
                    configDir: configDir.path(percentEncoded: false),
                    deviceName: deviceName,
                    watchMode: .off,
                    folderRoots: folderRoots
                )
                do {
                    try SyncdenCore.start(config: config, sink: sink)
                    done.resume(returning: true)
                } catch {
                    done.resume(throwing: error)
                }
            }
        }
    }

    /// End the run, a no-op when none is active: calls in flight answer
    /// first, then the run winds down. Returns once it has.
    func stop() async {
        await withCheckedContinuation { (done: CheckedContinuation<Void, Never>) in
            queue.async {
                SyncdenCore.stop()
                done.resume()
            }
        }
    }
}
