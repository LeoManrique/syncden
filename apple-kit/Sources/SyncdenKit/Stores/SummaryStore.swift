import Foundation
import Observation

/// Files, bytes and the last change of each folder Home lists, and their sums
/// for the facts line. A folder is re-read on its file, queue-exit and watch
/// events; every folder on a config write or a resync. A failed read keeps
/// the folder's last summary.
@MainActor @Observable
public final class SummaryStore {
    private let client: IPCClient
    private let bus: EventBus
    private let config: ConfigStore
    // Lazy: a stored-property initializer cannot capture `self`.
    @ObservationIgnored private lazy var chain = ReloadChain { [weak self] _ in
        await self?.fetch()
    }

    /// Each configured folder's summary, once its first read landed.
    public private(set) var byFolder: [String: SyncStats] = [:]

    /// The folders waiting for a re-read; the chain's next run takes them.
    @ObservationIgnored private var stale: Set<String> = []

    public init(client: IPCClient, bus: EventBus, config: ConfigStore) {
        self.client = client
        self.bus = bus
        self.config = config
    }

    /// Every folder's files and bytes together, once each folder has its
    /// summary; until then the facts line counts the folders alone, never a
    /// part of the total.
    public var totals: SummaryTotals? {
        let ids = config.folders.map(\.id)
        let summaries = ids.compactMap { byFolder[$0] }
        guard summaries.count == ids.count else { return nil }
        return SummaryTotals(files: summaries.reduce(0) { $0 + $1.total_files },
                             size: summaries.reduce(0) { $0 + $1.total_size })
    }

    public func start() {
        bus.subscribe(.fileEvent) { [weak self] data in
            guard let self else { return }
            // A decode miss can't be folder-filtered, so every folder is re-read.
            if let event = decode(FileEventInfo.self, data) {
                reload([event.sync_folder])
            } else {
                reloadAll()
            }
        }
        let folderEvents: [EventKind] = [
            .uploadCompleted, .uploadRemoved, .downloadCompleted, .downloadRemoved, .folderWatchStatusChanged,
        ]
        for kind in folderEvents {
            bus.subscribe(kind) { [weak self] data in
                guard let self else { return }
                if let event = decode(FolderScoped.self, data) {
                    reload([event.folder_id])
                } else {
                    reloadAll()
                }
            }
        }
        bus.subscribe(EventBus.resyncEventName) { [weak self] _ in self?.reloadAll() }
        config.onChange { [weak self] in self?.reloadAll() }
        reloadAll()
    }

    private func reloadAll() {
        reload(config.folders.map(\.id))
    }

    /// Through the chain: a burst of events is one round trip per folder plus
    /// one trailing run.
    private func reload(_ ids: [String]) {
        stale.formUnion(ids)
        Task { await chain.request(silent: true) }
    }

    private func fetch() async {
        let configured = Set(config.folders.map(\.id))
        let ids = stale.intersection(configured)
        stale = []
        // A removed folder's summary goes with it.
        let kept = byFolder.filter { configured.contains($0.key) }
        if kept.count != byFolder.count { byFolder = kept }
        let client = client
        await withTaskGroup(of: (String, SyncStats?).self) { group in
            for id in ids {
                group.addTask {
                    do {
                        return (id, try await client.getSyncStats(id))
                    } catch {
                        Log.warn("summary refresh \(id): \(error)")
                        return (id, nil)
                    }
                }
            }
            for await (id, stats) in group {
                guard let stats, configured.contains(id), byFolder[id] != stats else { continue }
                byFolder[id] = stats
            }
        }
    }
}

/// Every folder's files and bytes together.
public struct SummaryTotals: Equatable {
    public let files: Int64
    public let size: Int64
}
