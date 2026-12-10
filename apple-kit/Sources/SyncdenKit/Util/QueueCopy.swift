import Foundation

/// How Sync details reads its rows: the verbs, the pills, each row's line
/// under its name, and the titles of the moving rows by the relay's state.
public enum QueueCopy {
    /// An upload's verb. Exhaustive over the contract's `FileEventType`, so
    /// a new type is a compile error here.
    public static func verb(_ kind: FileEventType) -> String {
        switch kind {
        case .created: ContractCopy.queueVerbCreated
        case .modified: ContractCopy.queueVerbModified
        case .deleted: ContractCopy.queueVerbDeleted
        case .renamed: ContractCopy.queueVerbRenamed
        }
    }

    /// A row's way: an upload's verb, or "Download" (a fetch is a fetch).
    public static func way(_ direction: QueueEntry.Direction) -> String {
        switch direction {
        case let .upload(kind): verb(kind)
        case .download: ContractCopy.queueDownload
        }
    }

    /// A row's status pill text. Exhaustive, one case per status.
    public static func pillLabel(_ status: FileStatus) -> String {
        switch status {
        case .pending: ContractCopy.queuePillPending
        case .pendingDelete: ContractCopy.queuePillPendingDelete
        case .uploading: ContractCopy.queuePillUploading
        case .downloading: ContractCopy.queuePillDownloading
        case .synced: ContractCopy.queuePillSynced
        case .errorUpload: ContractCopy.queuePillErrorUpload
        case .errorDownload: ContractCopy.queuePillErrorDownload
        case .errorSave: ContractCopy.queuePillErrorSave
        case .ignored: ContractCopy.queuePillIgnored
        }
    }

    /// Where a row's file sits: its folder's name, then the directory
    /// inside it.
    @MainActor
    public static func location(_ entry: QueueEntry, config: ConfigStore) -> String {
        folderLocation(folder: config.name(of: entry.folderId), directory: dirname(entry.path))
    }

    /// A moving row's line: "Modify · tesis › chapters · 2.4 MB".
    @MainActor
    public static func transferDetail(_ entry: QueueEntry, config: ConfigStore) -> String {
        var parts = [way(entry.direction), location(entry, config: config)]
        if let size = entry.size, size > 0 { parts.append(formatSize(size)) }
        return parts.joined(separator: " · ")
    }

    /// A stuck row's line: "tesis › chapters · Upload · Storage full", or
    /// "… · retrying" for a row that recorded no reason. `limit` is the
    /// relay's per-file limit when one is known.
    @MainActor
    public static func stuckDetail(_ entry: QueueEntry, config: ConfigStore, limit: Int64?) -> String {
        let direction = switch entry.direction {
        case .upload: ContractCopy.syncDetailsUpload
        case .download: ContractCopy.queueDownload
        }
        let why = entry.failReason.map { FailReasonCopy.label($0, limit: limit) } ?? ContractCopy.syncDetailsRetrying
        return [location(entry, config: config), direction, why].joined(separator: " · ")
    }

    /// The moving rows' title: nothing moves until the relay answers.
    public static func activeTitle(relayStatus: String?) -> String {
        relayStatus == "connected" ? ContractCopy.syncDetailsActiveTitle : ContractCopy.syncDetailsWaitingTitle
    }

    /// Only a connection that comes back on its own promises the files go
    /// on their own; a stopped relay (an account error) says why on Home.
    public static func activeSubtitle(relayStatus: String?) -> String? {
        switch relayStatus {
        case "offline", "connecting", "disconnected": ContractCopy.syncDetailsWaitingSubtitle
        default: nil
        }
    }
}
