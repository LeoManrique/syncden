import Observation
import SwiftUI
import SyncdenKit

/// The one screen the root shows, in precedence order: everything before
/// the home fills the screen.
enum RootScreen: Equatable {
    case coreFailed(detail: String)
    case loading(label: String)
    case configError(String)
    case signIn
    case home
}

/// The root of the app: the core host, the client and event bus over it, the
/// stores, the navigator, folder access and the sync runs. The screens hold the
/// core while the app is in front; the stores start once and live for the app's lifetime.
@Observable
final class AppModel {
    let core: CoreHost
    let client: IPCClient
    let bus: EventBus
    let config: ConfigStore
    let relay: RelayStore
    let account: AccountStore
    let watchStatus: WatchStatusStore
    let queue: QueueStore
    let summary: SummaryStore
    let activity: ActivityStore
    let changes: ChangesStore
    let files: FilesStore
    let devices: DevicesStore
    let billing: BillingStore
    let tick = TickStore()
    let nav = Navigator()
    let access: FolderAccess
    let folders: FolderActions
    let syncActivity: SyncActivityWatch
    let background: BackgroundSync
    let syncNow: SyncNow
    private let run: SyncRun
    private let presence = ScenePresence()
    private var storesStarted = false

    /// How long the app, once left, keeps the core for the sync in hand:
    /// iOS gives about 30 s, and the stop (up to 15 s) needs its share.
    private static let leaveBudget: Duration = .seconds(15)

    init() {
        let bus = EventBus()
        let feed = DaemonEventFeed { event in bus.dispatch(event) }
        self.bus = bus
        let configDir = ConfigDirectory.url()
        #if E2E
        E2ELaunch.prepare(configDir: configDir)
        #endif
        let access = FolderAccess(directory: configDir)
        self.access = access
        let core = CoreHost(
            runtime: CoreRuntime(configDir: configDir, sink: CoreEventSink(feed: feed)),
            folderRoots: { access.roots() }
        )
        self.core = core
        client = IPCClient(transport: CoreTransport { await core.untilRunning() })
        config = ConfigStore(client: client, bus: bus)
        relay = RelayStore(client: client, bus: bus)
        account = AccountStore(client: client, relay: relay)
        watchStatus = WatchStatusStore(client: client, bus: bus)
        queue = QueueStore(client: client, bus: bus)
        summary = SummaryStore(client: client, bus: bus, config: config)
        activity = ActivityStore(client: client, bus: bus)
        changes = ChangesStore(client: client, bus: bus)
        files = FilesStore(client: client, bus: bus)
        devices = DevicesStore(client: client, bus: bus, relay: relay, visibility: presence)
        billing = BillingStore(client: client, relay: relay, visibility: presence)
        folders = FolderActions(config: config, access: access)
        let syncActivity = SyncActivityWatch(client: client, bus: bus, isRunning: { core.phase == .running })
        self.syncActivity = syncActivity
        // Before any run starts, so no run's hello is missed.
        syncActivity.start()
        core.onStopping = { syncActivity.runStopping() }
        run = SyncRun(core: core, client: client, activity: syncActivity)
        background = BackgroundSync(run: run)
        syncNow = SyncNow(run: run, queue: queue, bus: bus)
        // The next account starts on Home with no page pushed, and none of
        // the last one's files.
        relay.onSignInChange { [nav, files] in
            nav.reset()
            files.close(.all)
        }
        config.onChange { [nav, config, folders, activity] in
            let ids = Set(config.folders.map(\.id))
            nav.forgetFolders(except: ids, keeping: folders.rejoining)
            // A folder being picked again is briefly gone; its filter stays.
            activity.forgetFolders(except: ids.union(folders.rejoining.map { [$0] } ?? []))
        }
    }

    /// The app's status: the issues, the card, the tab badge and the notice.
    var status: StatusBoard {
        StatusBoard(
            host: .phone, config: config, relay: relay, queue: queue, watchStatus: watchStatus,
            billing: billing, summary: summary
        )
    }

    /// The Activity tab, filtered to `folder` (nil for every folder).
    func showActivity(folder: String?) {
        activity.show(folder: folder)
        nav.open(.activity)
    }

    /// A folder's state for its row and page.
    func folderMark(_ id: String) -> FolderMark {
        FolderMark.judge(watch: watchStatus.watch(for: id), connection: relay.status?.status, rows: queue.rows(of: id))
    }

    /// Whether the phone lost access to a folder it syncs: the folder is
    /// held until it is picked again.
    func lostAccess(_ id: String) -> Bool {
        #if E2E
        if let path = config.folders.first(where: { $0.id == id })?.path, E2ELaunch.inContainer(path) {
            return false
        }
        #endif
        return !access.reaches(id)
    }

    /// The root's screen, by the gating precedence.
    var rootScreen: RootScreen {
        if case let .failed(detail) = core.phase { return .coreFailed(detail: detail) }
        if !storesStarted { return .loading(label: ContractCopy.gatesStarting) }
        if config.loading || !relay.loaded { return .loading(label: ContractCopy.gatesLoading) }
        if let error = config.error { return .configError(error) }
        return relay.authenticated ? .home : .signIn
    }

    /// The screens hold the core while the app is in front, and let go once
    /// it is in the background. An inactive scene (the app switcher, a
    /// system sheet over it) keeps the hold.
    func scenePhaseChanged(_ phase: ScenePhase) {
        presence.phaseChanged(phase)
        switch phase {
        case .active:
            if !core.screensWanted { enter() }
        case .background:
            leave()
        default:
            break
        }
    }

    /// Start the core again after a failed boot (the error gate's Retry).
    func retry() {
        enter()
    }

    /// Hold the core for the screens, in line from this moment, then start
    /// the stores once. A return to a core that kept running in the
    /// background asks each folder for a pass.
    private func enter() {
        let hold = core.showScreens()
        Task {
            switch await hold.value {
            case .failed, .withdrawn:
                return
            case .joined:
                await run.passOnEveryFolder()
            case .booted:
                break
            }
            startStores()
        }
    }

    private func startStores() {
        guard !storesStarted else { return }
        storesStarted = true
        config.start()
        relay.start()
        watchStatus.start()
        queue.start()
        summary.start()
        activity.start()
        changes.start()
        files.start()
        devices.start()
        billing.start()
        tick.start()
    }

    /// The screens let go and the background runs are scheduled. With sync in
    /// hand, the core is kept until it settles or `leaveBudget` runs out. Does
    /// nothing when the screens hold no core, as in a background launch.
    private func leave() {
        guard core.screensWanted else { return }
        background.schedule()
        // Decided when the hand-over's turn comes: a boot still in line
        // reads no state yet, and its walk is work in hand too.
        let handOver = core.hideScreens(keepingFor: .leaving) { [syncActivity] in
            syncActivity.state != .idle && syncActivity.state != .stalled
        }
        let stretch = BackgroundStretch(name: "Finish syncing")
        let work = Task { [core, syncActivity] in
            if await handOver.value {
                let settled = await syncActivity.settled(within: Self.leaveBudget)
                Log.info("sync after leaving: \(settled.map { "\($0)" } ?? "not settled")")
                await core.release(.leaving)
            }
            stretch.end()
        }
        stretch.onExpiry = { work.cancel() }
    }
}
