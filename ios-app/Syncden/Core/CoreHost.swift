import Observation
import SyncdenCore
import SyncdenKit
import UIKit

/// Where the core stands for the screens.
enum CorePhase: Equatable {
    /// Nothing holds it.
    case stopped
    /// A start is on its way.
    case starting
    /// Calls can be made.
    case running
    /// The last start failed, with the core's reason.
    case failed(String)
}

/// What keeps the core running. A counted holder holds once per `hold` and
/// lets go once per `release`; the screens hold at most once, however many
/// times they ask.
enum CoreHolder: Hashable {
    /// The app is in front.
    case screens
    /// The app left with sync in hand, and finishes it in the time iOS gives
    /// a process that left the screen.
    case leaving
    /// A background run iOS launched: an app refresh or a processing task.
    case background
    /// "Sync now", kept going after the app leaves as a continued task.
    case syncNow

    var counted: Bool { self != .screens }
}

/// How a hold went.
enum CoreHold: Equatable {
    /// This hold booted the core, whose boot walks and pulls every folder.
    case booted
    /// The core was already running: the caller asks the folders for a pass
    /// when it needs one.
    case joined
    /// The core would not start; `phase` says why, and nothing is held.
    case failed
    /// The screens left before their hold's turn came, so nothing was held.
    case withdrawn
}

/// The one core run of this process, shared by everything that holds it. The
/// first hold boots it and the last release stops it. Holds and releases run
/// one at a time in the order they were asked for; the screens' step follows
/// the latest `screensWanted` when its turn comes.
@Observable
final class CoreHost {
    private(set) var phase: CorePhase = .stopped
    /// Whether the app is in front, as it last said.
    private(set) var screensWanted = false
    private let runtime: CoreRuntime
    /// Where each folder is for the next boot.
    private let folderRoots: () -> [String: String]
    /// Called as a run begins to stop: from then on nothing answers.
    @ObservationIgnored var onStopping: () -> Void = {}
    private var holds: [CoreHolder: Int] = [:]
    /// The last hold or release asked for; the next one waits for it.
    @ObservationIgnored private var lifecycle: Task<Void, Never>?
    /// Calls waiting for a run, resumed once one is running.
    @ObservationIgnored private var waiting: [CheckedContinuation<Void, Never>] = []

    init(runtime: CoreRuntime, folderRoots: @escaping () -> [String: String]) {
        self.runtime = runtime
        self.folderRoots = folderRoots
    }

    /// Returns once a run can take calls: at once while one does, else when
    /// the next start completes. A call made while the app returns waits for
    /// the boot instead of failing as unreachable.
    func untilRunning() async {
        guard phase != .running else { return }
        await withCheckedContinuation { waiting.append($0) }
    }

    /// Hold the core for `holder`, booting it, registered under the phone's
    /// current name with its folders where the app reaches them, unless it is
    /// running. Returns once calls can be made, or the boot failed.
    func hold(_ holder: CoreHolder) async -> CoreHold {
        await inOrder { await self.take(holder) }.value
    }

    /// Let go of one of `holder`'s holds; the last hold to go stops the core,
    /// and this returns once it has stopped. Releasing a holder that holds
    /// nothing changes nothing.
    func release(_ holder: CoreHolder) async {
        await inOrder { await self.drop(holder) }.value
    }

    /// The app came to the front: hold the core for the screens, in line
    /// from this moment.
    func showScreens() -> Task<CoreHold, Never> {
        screensWanted = true
        return inOrder {
            guard self.screensWanted else { return .withdrawn }
            return await self.take(.screens)
        }
    }

    /// The app left: the screens let go, in line from this moment, and
    /// `keeper` takes a hold of its own in the same step when the core is
    /// running and `needed` says so then, so the core does not stop in
    /// between.
    ///
    /// - Returns: whether `keeper` holds the core; it then releases it.
    func hideScreens(keepingFor keeper: CoreHolder, when needed: @escaping () -> Bool) -> Task<Bool, Never> {
        screensWanted = false
        return inOrder {
            let kept = self.phase == .running && needed()
            if kept { self.record(keeper) }
            if !self.screensWanted { await self.drop(.screens) }
            return kept
        }
    }

    private func take(_ holder: CoreHolder) async -> CoreHold {
        if phase == .running {
            record(holder)
            return .joined
        }
        phase = .starting
        do {
            let booted = try await runtime.start(deviceName: UIDevice.current.name, folderRoots: folderRoots())
            if booted { Log.info("core started for \(holder)") }
            record(holder)
            phase = .running
            let ready = waiting
            waiting = []
            for call in ready { call.resume() }
            return booted ? .booted : .joined
        } catch {
            Log.error("core start for \(holder): \(error)")
            phase = .failed(Self.reason(error))
            // The calls waiting for this boot fail at once instead of at
            // their deadline: no run will answer them.
            let failed = waiting
            waiting = []
            for call in failed { call.resume() }
            return .failed
        }
    }

    private func drop(_ holder: CoreHolder) async {
        guard let count = holds[holder] else { return }
        holds[holder] = count > 1 ? count - 1 : nil
        guard holds.isEmpty, phase == .running else { return }
        phase = .stopped
        onStopping()
        await runtime.stop()
        Log.info("core stopped: \(holder) was its last holder")
    }

    private func record(_ holder: CoreHolder) {
        holds[holder] = holder.counted ? (holds[holder] ?? 0) + 1 : 1
    }

    /// Queue `step` behind every hold and release asked for before this call,
    /// and return it. The line is fixed here, when the call is made, not when
    /// the step's task first runs.
    private func inOrder<T: Sendable>(_ step: @escaping () async -> T) -> Task<T, Never> {
        let previous = lifecycle
        let task = Task {
            await previous?.value
            return await step()
        }
        lifecycle = Task { _ = await task.value }
        return task
    }

    /// The core's own sentence for a failed boot, with its causes.
    private static func reason(_ error: any Error) -> String {
        if case let CoreError.StartFailed(message) = error { return message }
        return String(describing: error)
    }
}

/// Time iOS gives a process that left the screen to finish a piece of work
/// before suspending it, about 30 s. Ends when the work calls `end`, or when
/// the time runs out, after `onExpiry` has run; the work must then wrap up at
/// once.
final class BackgroundStretch {
    /// Tells the work its time ran out; it must return at once.
    var onExpiry: () -> Void = {}
    private var id = UIBackgroundTaskIdentifier.invalid

    init(name: String) {
        id = UIApplication.shared.beginBackgroundTask(withName: name) { [weak self] in
            self?.onExpiry()
            self?.end()
        }
    }

    func end() {
        guard id != .invalid else { return }
        UIApplication.shared.endBackgroundTask(id)
        id = .invalid
    }
}
