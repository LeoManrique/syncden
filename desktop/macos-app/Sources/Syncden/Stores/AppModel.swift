import AppKit
import Foundation
import Observation
import SyncdenKit

/// Where the app stands with the daemon: `starting` while a service attempt
/// (the launch, or a Retry) runs; `ready` once a compatible daemon answered;
/// `unavailable` with the attempt's reason otherwise.
enum DaemonPhase: Equatable {
    case starting
    case ready
    case unavailable(detail: String)
}

/// The one screen the app root shows, in precedence
/// order. The main shell is the last: everything before it fills the window.
enum RootScreen: Equatable {
    case daemonUnavailable(detail: String)
    case loading(label: String)
    case configError(String)
    case signIn
    case shell
}

/// Root application model: owns the IPC client, the event bus, all the
/// stores, and the host lifecycle (daemon connect → SSE forwarder → store
/// init). Injected into the SwiftUI environment; views read it via
/// `@Environment(AppModel.self)`.
@MainActor @Observable
final class AppModel {
    /// Process-wide instance, shared with the AppDelegate and menu commands
    /// (which cannot read the SwiftUI environment).
    static let shared = AppModel()

    let client: IPCClient
    /// The socket the client and the event stream share.
    private let transport: UnixSocketTransport
    let bus = EventBus()
    private var eventStream: EventStream?

    // The stores.
    let theme = ThemeStore()
    let tick = TickStore()
    let version = VersionStore()
    let update = UpdateStore()
    let visibility = AppVisibility()
    let config: ConfigStore
    let relay: RelayStore
    let login: LoginStore
    let activity: ActivityStore
    let changes: ChangesStore
    let queue: QueueStore
    let files: FilesStore
    let devices: DevicesStore
    let watchStatus: WatchStatusStore
    let billing: BillingStore
    let summary: SummaryStore

    /// Which page the main shell shows.
    let nav = Navigator()
    /// The outermost gate RootView renders on: the loading gate while an
    /// attempt runs, the shell once `ready`, and the error gate with the
    /// reason and a Retry on `unavailable`, so the stores never start against
    /// a dead socket.
    var daemonPhase: DaemonPhase = .starting
    /// Set when the daemon answering the event stream is not this build's.
    /// Never cleared: only a relaunch resolves it.
    var versionMismatch: VersionMismatch?
    /// A relaunch is starting: its buttons are inert meanwhile.
    private(set) var relaunching = false
    private var started = false
    /// The in-flight service attempt (single-flight): a Retry issued while one
    /// runs rides it out instead of spawning a second daemon.
    private var connectAttempt: Task<Void, Never>?
    /// Stores subscribe to the bus exactly once, even across daemon-connect
    /// retries, so a retry never double-subscribes.
    private var storesStarted = false

    /// Active design tokens for the selected theme.
    var tokens: Tokens { Tokens.current(theme.current) }

    /// Onboarding gate: collapse to the login screen until authenticated.
    var notOnboarded: Bool { !relay.authenticated }

    /// The root's screen, by the gating precedence. Loading covers both the
    /// daemon attempt and the first loads, so the spinner grace runs once
    /// across the phase flip.
    var rootScreen: RootScreen {
        if case let .unavailable(detail) = daemonPhase { return .daemonUnavailable(detail: detail) }
        if daemonPhase == .starting || config.loading || !relay.loaded {
            return .loading(label: daemonPhase == .starting ? ContractCopy.gatesStarting : ContractCopy.gatesLoading)
        }
        if let error = config.error { return .configError(error) }
        return notOnboarded ? .signIn : .shell
    }

    init() {
        let transport = UnixSocketTransport(socket: Paths.socket())
        let client = IPCClient(transport: transport)
        self.transport = transport
        self.client = client
        config = ConfigStore(client: client, bus: bus)
        relay = RelayStore(client: client, bus: bus)
        login = LoginStore(client: client, bus: bus, relay: relay)
        activity = ActivityStore(client: client, bus: bus)
        changes = ChangesStore(client: client, bus: bus)
        queue = QueueStore(client: client, bus: bus)
        files = FilesStore(client: client, bus: bus)
        devices = DevicesStore(client: client, bus: bus, relay: relay, visibility: visibility)
        watchStatus = WatchStatusStore(client: client, bus: bus)
        billing = BillingStore(client: client, relay: relay, visibility: visibility)
        summary = SummaryStore(client: client, bus: bus, config: config)
    }

    /// Runs once at app launch: apply the theme/clock immediately, then connect
    /// to (or spawn) the daemon, start the SSE forwarder, and initialize the
    /// data stores. The forwarder reconnects on its own, so events flow even if
    /// the daemon comes up after this attempt.
    func start() {
        guard !started else { return }
        started = true

        tick.start()
        // Host-local: the update check needs no daemon, and matters most when
        // the daemon cannot start (an update may be the fix).
        update.start()

        connect()
    }

    /// Runs one service attempt unless one is already in flight. The check and
    /// the assignment happen without a suspension in between (main actor), so
    /// two callers can never start two attempts.
    private func connect() {
        guard connectAttempt == nil else { return }
        connectAttempt = Task { [self] in
            await connectAndStartStores()
            connectAttempt = nil
        }
    }

    /// Ensures the daemon is reachable, then brings up the SSE forwarder and the
    /// data stores, at most once. When `ensureRunning` gives up, the phase
    /// carries its reason and the UI offers a Retry.
    private func connectAndStartStores() async {
        daemonPhase = .starting
        let socket = Paths.socket()
        switch await DaemonControl.ensureRunning(socket: socket) {
        case let .failure(reason):
            Log.warn("daemon not reachable: \(reason)")
            daemonPhase = .unavailable(detail: String(describing: reason))
            return
        case .success:
            Log.info("connected to syncdend at \(socket.path)")
            daemonPhase = .ready
        }

        guard !storesStarted else { return }
        storesStarted = true

        // Subscribed before the stream starts: the first hello may already
        // carry the mismatch.
        bus.subscribe(EventBus.versionMismatchEventName) { [weak self] data in
            guard let self, let mismatch = try? IPCClient.decoder.decode(VersionMismatch.self, from: data) else {
                return
            }
            self.versionMismatch = mismatch
        }
        let stream = EventStream(transport: transport) { [weak self] event in
            self?.bus.dispatch(event)
        }
        stream.start()
        eventStream = stream

        // A folder's page closes with the folder, and so does Activity's
        // filter on it.
        config.onChange { [weak self] in
            guard let self else { return }
            let ids = Set(config.folders.map(\.id))
            nav.forgetFolders(except: ids)
            activity.forgetFolders(except: ids)
        }
        visibility.start()
        config.start()
        relay.start()
        login.start()
        activity.start()
        changes.start()
        queue.start()
        files.start()
        devices.start()
        watchStatus.start()
        billing.start()
        summary.start()
    }

    /// The Activity page, filtered to `folder` (every folder for nil): a
    /// folder's "See all in Activity".
    func showActivity(folder: String?) {
        activity.show(folder: folder)
        nav.go(.activity)
    }

    /// Retry the daemon connection after a failed launch (RootView's Retry).
    func retryDaemonConnection() {
        connect()
    }

    /// Starts this bundle again as a new instance, then quits; the new
    /// instance's startup handshake replaces the mismatched daemon. When the
    /// new instance cannot start, the app keeps running.
    func relaunch() async {
        guard !relaunching else { return }
        relaunching = true
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.createsNewApplicationInstance = true
        do {
            _ = try await NSWorkspace.shared.openApplication(at: Bundle.main.bundleURL, configuration: configuration)
        } catch {
            Log.error("relaunch: \(error)")
            relaunching = false
            return
        }
        NSApplication.shared.terminate(nil)
    }
}
