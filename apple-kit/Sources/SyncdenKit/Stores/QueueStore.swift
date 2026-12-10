import Foundation
import Observation

/// An upload parked over the plan's per-file limit. The sync service does not
/// retry it: it waits on this device until the limit allows it or the file
/// changes, so every count keeps it apart from the retrying rows.
public func isTooLarge(status: FileStatus, reason: FailReason?) -> Bool {
    status == .errorUpload && reason == .fileTooLarge
}

/// Where a listed queue row counts. Each status lands in the bucket its row
/// pill names (`StatusStyles.queuePillLabel`): the statuses a queue row never
/// carries read as pending there, and count as pending here. A parked upload
/// is its own bucket, never retrying.
public enum QueueBucket: Equatable {
    case uploading, pending, downloading, retrying, tooLarge

    public init(status: FileStatus, reason: FailReason?) {
        if isTooLarge(status: status, reason: reason) {
            self = .tooLarge
            return
        }
        switch status {
        case .uploading: self = .uploading
        case .downloading: self = .downloading
        case .errorUpload, .errorDownload: self = .retrying
        case .pending, .pendingDelete, .synced, .errorSave, .ignored: self = .pending
        }
    }
}

/// Listed queue rows counted by bucket, over both directions: the Sync
/// details subtitle's counts over every row, so its parts always add up to
/// the header pill, and a folder's counts over its own rows.
public struct QueueCounts: Equatable {
    public var uploading = 0
    public var pending = 0
    public var downloading = 0
    public var retrying = 0
    public var tooLarge = 0
    /// The retrying uploads the relay refused because the account's storage
    /// is full: a part of `retrying` that Home explains with its own issue.
    public var storageFull = 0

    public init() {}

    public init(uploads: [PendingUpload], downloads: [PendingDownload]) {
        for row in uploads { add(row.status, reason: row.fail_reason) }
        for row in downloads { add(row.status, reason: row.fail_reason) }
    }

    /// Rows moving or waiting their turn: neither retrying nor parked.
    public var moving: Int { uploading + pending + downloading }

    /// The retrying rows a full storage does not explain.
    public var failed: Int { retrying - storageFull }

    public var total: Int { moving + retrying + tooLarge }

    fileprivate mutating func add(_ status: FileStatus, reason: FailReason?) {
        switch QueueBucket(status: status, reason: reason) {
        case .uploading: uploading += 1
        case .pending: pending += 1
        case .downloading: downloading += 1
        case .retrying:
            retrying += 1
            if reason == .storageFull { storageFull += 1 }
        case .tooLarge: tooLarge += 1
        }
    }
}

/// One listed row of either queue, as Sync details lists it.
public struct QueueEntry: Identifiable {
    public enum Direction {
        /// This device sends the change: a create, an edit, a delete or a
        /// rename.
        case upload(FileEventType)
        /// This device fetches the file.
        case download
    }

    /// The direction and the row's queue key: an upload and a download of
    /// one file are two rows.
    public let id: String
    public let folderId: String
    public let path: String
    public let direction: Direction
    /// Unknown for a download until it lands.
    public let size: Int64?
    public let status: FileStatus
    /// Why the row failed; only on a row in error that recorded one.
    public let failReason: FailReason?

    public var bucket: QueueBucket { QueueBucket(status: status, reason: failReason) }
}

/// Orders one queue list's live events against its snapshot by bus id: an
/// event at or below the snapshot's `head_id` is already in the rows. Events
/// that arrive while a snapshot is in flight are held until it lands.
public struct SnapshotOrder {
    private var head: UInt64 = 0
    private var held: [DaemonEvent]?

    /// Whether `event` applies now: false when a snapshot in flight holds it,
    /// or when the current snapshot already covers it.
    public mutating func admit(_ event: DaemonEvent) -> Bool {
        if held != nil {
            held?.append(event)
            return false
        }
        return covers(event) == false
    }

    /// Start holding events: called before the snapshot request is sent.
    public mutating func beginSnapshot() {
        held = []
    }

    /// Seat the snapshot's head and hand back, in arrival order, the held
    /// events it does not cover.
    public mutating func endSnapshot(head: UInt64) -> [DaemonEvent] {
        self.head = head
        let pending = (held ?? []).filter { covers($0) == false }
        held = nil
        return pending
    }

    private func covers(_ event: DaemonEvent) -> Bool {
        guard let id = event.id else { return false }
        return id <= head
    }
}

/// Both directions of the daemon's work queue, each a snapshot plus live
/// row events. Every count is folded from the listed rows; `queue:stats-changed`
/// only signals when a list needs re-pulling.
@MainActor @Observable
public final class QueueStore {
    private let client: IPCClient
    private let bus: EventBus

    public var items: [PendingUpload] = [] {
        didSet { refold() }
    }
    public var downloads: [PendingDownload] = [] {
        didSet { refold() }
    }

    /// The listed rows of both directions per folder, refolded in one pass on
    /// every list change.
    public private(set) var byFolder: [String: QueueCounts] = [:]

    @ObservationIgnored private var uploadsOrder = SnapshotOrder()
    @ObservationIgnored private var downloadsOrder = SnapshotOrder()

    /// The events that take a row off each list; every other queue event
    /// upserts its row.
    private static let uploadExits: Set<String> = [EventKind.uploadCompleted.rawValue, EventKind.uploadRemoved.rawValue]
    private static let downloadExits: Set<String> = [EventKind.downloadCompleted.rawValue, EventKind.downloadRemoved.rawValue]

    public init(client: IPCClient, bus: EventBus) {
        self.client = client
        self.bus = bus
    }

    /// The subtitle's buckets over every listed row.
    public var counts: QueueCounts { QueueCounts(uploads: items, downloads: downloads) }

    /// Every listed row, both directions: the header pill and the status
    /// line's "Syncing N files".
    public var totalQueued: Int { items.count + downloads.count }

    /// The listed rows grouped by their pill, in a fixed order, a group with
    /// no rows left out: "2 uploading · 5 pending". The parts always add up
    /// to `totalQueued`, since both count the same rows.
    public var summary: String {
        if totalQueued == 0 { return ContractCopy.queueEmpty }
        let counts = counts
        let parts: [(String, Int)] = [
            (ContractCopy.queueUploading, counts.uploading),
            (ContractCopy.queuePending, counts.pending),
            (ContractCopy.queueDownloading, counts.downloading),
            (ContractCopy.queueRetrying, counts.retrying),
            (ContractCopy.queueTooLarge, counts.tooLarge),
        ]
        return parts.filter { $0.1 > 0 }
            .map { fillCopy($0.0, ["count": "\($0.1)"]) }
            .joined(separator: " · ")
    }

    /// Every listed row, the uploads then the downloads, each in the
    /// daemon's order (oldest first).
    public var entries: [QueueEntry] {
        items.map {
            QueueEntry(id: "up:\($0.queueKey)", folderId: $0.folder_id, path: $0.file_path,
                       direction: .upload($0.event_type), size: $0.file_size, status: $0.status,
                       failReason: $0.fail_reason)
        } + downloads.map {
            QueueEntry(id: "down:\($0.queueKey)", folderId: $0.folder_id, path: $0.file_path,
                       direction: .download, size: $0.file_size, status: $0.status,
                       failReason: $0.fail_reason)
        }
    }

    /// The folders with a retrying row a full storage does not explain, in
    /// either direction.
    public var failedFolders: Set<String> { folders { $0.failed > 0 } }

    /// The folders with a parked too-large upload.
    public var tooLargeFolders: Set<String> { folders { $0.tooLarge > 0 } }

    /// A folder's listed rows; none when it has no row.
    public func rows(of folderId: String) -> QueueCounts {
        byFolder[folderId] ?? QueueCounts()
    }

    private func folders(where include: (QueueCounts) -> Bool) -> Set<String> {
        Set(byFolder.filter { include($0.value) }.keys)
    }

    private func refold() {
        var folded: [String: QueueCounts] = [:]
        for row in items { folded[row.folder_id, default: QueueCounts()].add(row.status, reason: row.fail_reason) }
        for row in downloads { folded[row.folder_id, default: QueueCounts()].add(row.status, reason: row.fail_reason) }
        byFolder = folded
    }

    public func start() {
        refresh()
        // The daemon reports every change to a listed row, in commit order:
        // `queued`, `started` and `failed` carry the row's new status,
        // `completed` and `removed` take it off the list.
        let uploadKinds: [EventKind] = [.uploadQueued, .uploadStarted, .uploadFailed, .uploadCompleted, .uploadRemoved]
        for kind in uploadKinds {
            bus.subscribeEvents(kind) { [weak self] event in self?.receiveUpload(event) }
        }
        let downloadKinds: [EventKind] = [.downloadStarted, .downloadFailed, .downloadCompleted, .downloadRemoved]
        for kind in downloadKinds {
            bus.subscribeEvents(kind) { [weak self] event in self?.receiveDownload(event) }
        }
        bus.subscribe(.queueStatsChanged) { [weak self] data in
            guard let self else { return }
            guard let stats = decode(QueueStats.self, data) else { self.refresh(); return }
            // A depth that disagrees with the listed rows re-pulls that list.
            if stats.uploads.total != Int64(self.items.count) { self.refreshUploads() }
            if stats.downloads.total != Int64(self.downloads.count) { self.refreshDownloads() }
        }
        // Re-pull the snapshots on resync.
        bus.subscribe(EventBus.resyncEventName) { [weak self] _ in self?.refresh() }
    }

    /// Each half re-pulls through its own chain, so overlapping re-pulls never
    /// land out of order. Lazy: a stored-property initializer cannot capture
    /// `self`.
    @ObservationIgnored private lazy var uploadsChain = ReloadChain { [weak self] _ in
        await self?.fetchUploads()
    }
    @ObservationIgnored private lazy var downloadsChain = ReloadChain { [weak self] _ in
        await self?.fetchDownloads()
    }

    /// Re-pull the authoritative snapshots of both queues.
    public func refresh() {
        refreshUploads()
        refreshDownloads()
    }

    private func refreshUploads() {
        Task { await uploadsChain.request(silent: true) }
    }

    private func refreshDownloads() {
        Task { await downloadsChain.request(silent: true) }
    }

    private func fetchUploads() async {
        uploadsOrder.beginSnapshot()
        let snapshot = await client.getPendingUploads()
        items = snapshot.uploads
        for event in uploadsOrder.endSnapshot(head: snapshot.head_id) { applyUpload(event) }
    }

    private func fetchDownloads() async {
        downloadsOrder.beginSnapshot()
        let snapshot = await client.getPendingDownloads()
        downloads = snapshot.downloads
        for event in downloadsOrder.endSnapshot(head: snapshot.head_id) { applyDownload(event) }
    }

    private func receiveUpload(_ event: DaemonEvent) {
        if uploadsOrder.admit(event) { applyUpload(event) }
    }

    private func receiveDownload(_ event: DaemonEvent) {
        if downloadsOrder.admit(event) { applyDownload(event) }
    }

    private func applyUpload(_ event: DaemonEvent) {
        if !Self.apply(event, exits: Self.uploadExits, to: &items) { refreshUploads() }
    }

    private func applyDownload(_ event: DaemonEvent) {
        if !Self.apply(event, exits: Self.downloadExits, to: &downloads) { refreshDownloads() }
    }

    /// Moves one row for a live event: an exit removes it, any other kind
    /// updates it or appends it (oldest first). Returns false when the payload
    /// does not decode.
    private static func apply<Row: QueueRow>(_ event: DaemonEvent, exits: Set<String>, to rows: inout [Row]) -> Bool {
        guard let row = decode(Row.self, event.payload) else { return false }
        if exits.contains(event.type) {
            rows.removeAll { $0.queueKey == row.queueKey }
        } else if let index = rows.firstIndex(where: { $0.queueKey == row.queueKey }) {
            rows[index] = row
        } else {
            rows.append(row)
        }
        return true
    }
}
