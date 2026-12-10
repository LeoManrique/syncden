import Foundation
import Observation

/// The files of the browser on screen: the local index rows and what this
/// device last sent or received of each file, for the browser's scope. One
/// browser shows at a time and opens and closes the store on its scope;
/// pushes re-read it only while open. Also runs "Delete on every device".
@MainActor @Observable
public final class FilesStore {
    private let client: IPCClient
    private let bus: EventBus
    // Lazy: a stored-property initializer cannot capture `self`.
    @ObservationIgnored private lazy var chain = ReloadChain { [weak self] silent in
        await self?.fetch(silent: silent)
    }

    /// What the browser on screen shows; nil while none does.
    public private(set) var scope: FileScope?
    /// The scope the rows on hand belong to: the open one, or the one a
    /// browser closed while keeping its rows.
    @ObservationIgnored private var heldScope: FileScope?
    public private(set) var files: [TrackedFile] = []
    /// `files` indexed, rebuilt only when they change.
    public private(set) var index = FileIndex.empty
    /// The relay-side record of each file. A file missing here was never
    /// sent or received yet.
    public private(set) var remote: [FileRef: RemoteFileStateInfo] = [:]
    /// Whether a read of the open scope has landed.
    public private(set) var loaded = false
    public private(set) var loading = false
    public private(set) var error: String?

    /// One message per file: set by a refused delete, cleared by the next
    /// attempt, by Cancel, and when the file leaves the relay-side list.
    public private(set) var deleteErrors: [FileRef: String] = [:]

    /// The files with a delete in flight; their button is disabled.
    private var deleting: Set<FileRef> = []

    public init(client: IPCClient, bus: EventBus) {
        self.client = client
        self.bus = bus
    }

    public func isDeleting(_ file: FileRef) -> Bool {
        deleting.contains(file)
    }

    public func start() {
        bus.subscribe(.fileEvent) { [weak self] data in
            guard let self else { return }
            // A decode miss can't be folder-filtered, so it reloads.
            let folder = decode(FileEventInfo.self, data)?.sync_folder
            reload(for: folder)
        }
        // A row's status moves through the queues without a file event:
        // waiting, sending, settled, failing, leaving.
        let queueEvents: [EventKind] = [
            .uploadQueued, .uploadStarted, .uploadCompleted, .uploadFailed, .uploadRemoved,
            .downloadStarted, .downloadCompleted, .downloadFailed, .downloadRemoved,
        ]
        for kind in queueEvents {
            bus.subscribe(kind) { [weak self] data in
                guard let self else { return }
                reload(for: decode(FolderScoped.self, data)?.folder_id)
            }
        }
        // An ignore edit relabels rows without touching either queue.
        bus.subscribe(.configChanged) { [weak self] _ in self?.reload() }
        bus.subscribe(EventBus.resyncEventName) { [weak self] _ in self?.reload() }
    }

    /// A browser appeared for `scope`: a first read, with nothing of another
    /// scope left on screen meanwhile. Rows kept for the same scope stay
    /// while a quiet read brings them up to date.
    public func open(_ scope: FileScope) async {
        self.scope = scope
        if heldScope != scope {
            heldScope = scope
            setFiles([])
            remote = [:]
            loaded = false
            error = nil
            deleteErrors = [:]
        }
        await load(silent: loaded)
    }

    /// The browser went away; one of another scope opened since keeps the
    /// store. `keepsRows` holds the rows and their delete messages for the
    /// same scope's next open.
    public func close(_ scope: FileScope, keepsRows: Bool = false) {
        if self.scope == scope { self.scope = nil }
        if !keepsRows, heldScope == scope { heldScope = nil }
    }

    /// The error card's Retry.
    public func retry() async {
        await load(silent: false)
    }

    /// A push about `folder` (nil when it could not be read): re-read when
    /// the open scope may cover it.
    private func reload(for folder: String?) {
        if folder.map({ scope?.contains($0) ?? false }) ?? true { reload() }
    }

    /// A push-driven, silent reload through the chain: a burst of events is
    /// one round trip plus one trailing run. Skipped while no browser shows.
    private func reload() {
        guard scope != nil else { return }
        Task { await load(silent: true) }
    }

    /// `silent` leaves the flags alone so a push-driven read updates the rows
    /// in place; a foreground read shows the error card only when it fails.
    private func load(silent: Bool) async {
        if !silent { loading = true }
        await chain.request(silent: silent)
        if !silent { loading = false }
    }

    private func fetch(silent: Bool) async {
        guard let scope else { return }
        do {
            async let tracked = client.getTrackedFiles(scope.folderQuery)
            async let confirmed = client.getRemoteFiles(scope.folderQuery)
            let newFiles = try await tracked
            let newRemote = Dictionary(
                try await confirmed.states.map { (FileRef(folderId: $0.sync_folder, path: $0.remote_path), $0) },
                uniquingKeysWith: { first, _ in first })
            // The browser moved to another scope during the round trip.
            guard scope == self.scope else { return }
            // Diff-guarded: a read that returns what is on screen leaves the
            // tree, and its expansion, alone.
            if newFiles != files { setFiles(newFiles) }
            if newRemote != remote {
                remote = newRemote
                let kept = deleteErrors.filter { newRemote[$0.key] != nil }
                if kept.count != deleteErrors.count { deleteErrors = kept }
            }
            loaded = true
            // Any success retires an earlier failure.
            error = nil
        } catch {
            Log.warn("files refresh \(scope.folderQuery.isEmpty ? "all" : scope.folderQuery): \(error)")
            if !silent, scope == self.scope { self.error = ContractCopy.filesLoadFailed }
        }
    }

    /// The rows and their index change together, so the tree is built once
    /// per change of the rows.
    private func setFiles(_ rows: [TrackedFile]) {
        files = rows
        index = FileIndex(rows)
    }

    /// The confirmed delete: one attempt for the file. Returns whether the
    /// daemon accepted it; the file then leaves through the daemon's pushes.
    @discardableResult
    public func delete(_ file: FileRef) async -> Bool {
        guard scope?.contains(file.folderId) == true, let state = remote[file] else { return false }
        guard !deleting.contains(file) else { return false }
        deleting.insert(file)
        deleteErrors[file] = nil
        defer { deleting.remove(file) }
        do {
            try await client.deleteRemoteFile(fileIdentityId: state.file_identity_id, syncFolder: file.folderId)
            return true
        } catch {
            Log.error("delete \(file.folderId)/\(file.path): \(error)")
            // The daemon may have applied the delete after the deadline.
            if case .timeout? = error as? IPCError { reload() }
            // A file no longer listed or in scope takes no message.
            if scope?.contains(file.folderId) == true, remote[file] != nil {
                deleteErrors[file] = fillCopy(
                    ContractCopy.filesDeleteFailed,
                    ["name": basename(file.path), "detail": IPCError.userDetail(of: error)])
            }
            return false
        }
    }

    /// The user dismissed the confirm a message sits under.
    public func dismissDeleteError(_ file: FileRef) {
        deleteErrors[file] = nil
    }
}

/// The delete's question, naming how many devices sync the folder
/// (`DevicesStore.deviceCount`); nil asks about every device without a number.
public func deleteQuestion(_ name: String, devices: Int?) -> String {
    guard let devices else { return fillCopy(ContractCopy.filesDeleteQuestion, ["name": name]) }
    if devices <= 1 { return fillCopy(ContractCopy.filesDeleteQuestionOne, ["name": name]) }
    return fillCopy(ContractCopy.filesDeleteQuestionMany, ["name": name, "count": "\(devices)"])
}
