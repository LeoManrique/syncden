import Foundation
import Observation

/// Each folder's watch status, from the daemon's snapshot and its pushes.
@MainActor @Observable
public final class WatchStatusStore {
    private let client: IPCClient
    private let bus: EventBus

    /// Each folder's last reported watch status, `reason` included.
    public var statuses: [String: FolderWatchStatus] = [:]

    public init(client: IPCClient, bus: EventBus) {
        self.client = client
        self.bus = bus
    }

    /// `nil` until the folder's status has been received.
    public func watch(for folderId: String) -> FolderWatchStatus? { statuses[folderId] }

    public func start() {
        bus.subscribe(.configChanged) { [weak self] _ in
            guard let self else { return }
            Task { await self.refresh() }
        }
        bus.subscribe(.folderWatchStatusChanged) { [weak self] data in
            guard let self else { return }
            // A decode miss re-pulls the whole map.
            guard let status = decode(FolderWatchStatus.self, data) else {
                Task { await self.refresh() }
                return
            }
            self.statuses[status.folder_id] = status
        }
        bus.subscribe(EventBus.resyncEventName) { [weak self] _ in
            guard let self else { return }
            Task { await self.refresh() }
        }
        Task { await refresh() }
    }

    public func refresh() async {
        let list = await client.getAllFolderWatchStatuses()
        var map: [String: FolderWatchStatus] = [:]
        for entry in list { map[entry.folder_id] = entry }
        statuses = map
    }
}
