import Foundation

/// A folder's state as its row says it: a small mark and a few words.
/// Judged by `judge`; the counts are the folder's listed queue rows.
public enum FolderMark: Equatable, Sendable {
    case upToDate
    /// Rows moving or waiting their turn.
    case syncing(files: Int)
    /// Offline with rows waiting.
    case waiting(changes: Int)
    /// Rows the sync service keeps retrying.
    case failed(files: Int)
    /// Uploads over the plan's per-file limit, waiting until they fit.
    case tooLarge(files: Int)
    case paused
    /// The folder's location is gone.
    case missing
    /// Nothing watches the folder, for another reason.
    case unavailable
    /// The relay refused this device: every folder stops.
    case stopped
    /// Offline with nothing waiting: not known to be up to date.
    case offline
    /// Reaching the relay: the last known state no longer counts.
    case connecting
    /// Not connected and not trying.
    case disconnected
    /// Watched with periodic scans (`degraded`) or on demand (`unarmed`).
    case limited(status: String)

    /// A folder's state: its own watch status first (paused, unwatchable),
    /// then the relay refusing the device, then its retrying rows, then its
    /// too-large ones, then the connection, then whether rows move, and last
    /// a watch that only scans. `on_demand` is a normal state, so it reads
    /// as up to date.
    public static func judge(watch: FolderWatchStatus?, connection: String?, rows: QueueCounts) -> FolderMark {
        switch watch?.status {
        case "paused": return .paused
        case "error": return watch?.reason == "root missing" ? .missing : .unavailable
        default: break
        }
        if connection == "error" { return .stopped }
        if rows.retrying > 0 { return .failed(files: rows.retrying) }
        if rows.tooLarge > 0 { return .tooLarge(files: rows.tooLarge) }
        switch connection {
        case "connected":
            break
        case "connecting":
            return .connecting
        case "offline":
            return rows.total > 0 ? .waiting(changes: rows.total) : .offline
        default:
            return .disconnected
        }
        if rows.moving > 0 { return .syncing(files: rows.moving) }
        if let status = watch?.status, status == "degraded" || status == "unarmed" { return .limited(status: status) }
        return .upToDate
    }

    public var words: String {
        switch self {
        case .upToDate:
            return ContractCopy.statusUpToDate
        case let .syncing(files):
            return files == 1
                ? ContractCopy.statusSyncingFile
                : fillCopy(ContractCopy.statusSyncingFiles, ["count": "\(files)"])
        case let .waiting(changes):
            return changes == 1
                ? ContractCopy.homeChangeWaiting
                : fillCopy(ContractCopy.homeChangesWaiting, ["count": "\(changes)"])
        case let .failed(files):
            return files == 1
                ? ContractCopy.statusFileFailed
                : fillCopy(ContractCopy.statusFilesFailed, ["count": "\(files)"])
        case let .tooLarge(files):
            return files == 1
                ? ContractCopy.statusFileTooLarge
                : fillCopy(ContractCopy.statusFilesTooLarge, ["count": "\(files)"])
        case .paused:
            return ContractCopy.watchBadgePaused
        case .missing:
            return ContractCopy.foldersMissing
        case .unavailable:
            return ContractCopy.watchBadgeError
        case .stopped:
            return ContractCopy.foldersStopped
        case .offline:
            return ContractCopy.relayOfflinePillOther
        case .connecting:
            return ContractCopy.relayPillConnecting
        case .disconnected:
            return ContractCopy.relayPillDisconnected
        case let .limited(status):
            return WatchStatusCopy.label(status) ?? ContractCopy.watchBadgeDegraded
        }
    }

    /// Whether the mark comes from the folder's stuck rows (retrying or too
    /// large): its page then explains each kind it holds under the header.
    public var isStuckRows: Bool {
        switch self {
        case .failed, .tooLarge: return true
        case .upToDate, .syncing, .waiting, .paused, .missing, .unavailable, .stopped, .offline, .connecting,
             .disconnected, .limited:
            return false
        }
    }

    /// Reaching the relay greys the folder's name out until it is back.
    public var dimsName: Bool { self == .connecting }
}

/// A folder's watch state in a word and its explanation. `degraded`,
/// `unarmed` and `error` also carry a line saying what that means. A status
/// not received yet has no word.
public enum WatchStatusCopy {
    public static func label(_ status: String?) -> String? {
        switch status {
        case "watching": return ContractCopy.watchBadgeWatching
        case "paused": return ContractCopy.watchBadgePaused
        case "degraded": return ContractCopy.watchBadgeDegraded
        case "unarmed": return ContractCopy.watchBadgeUnarmed
        case "on_demand": return ContractCopy.watchBadgeOnDemand
        case "error": return ContractCopy.watchBadgeError
        default: return nil
        }
    }

    /// The line under a `degraded`, `unarmed` or `error` row; nothing for the
    /// other states. A reason outside the contract's set is shown as the
    /// daemon sent it.
    public static func explanation(status: String?, reason: String?) -> String? {
        switch status {
        case "degraded":
            return ContractCopy.watchExplainDegraded
        case "unarmed":
            return ContractCopy.watchExplainUnarmed
        case "error":
            switch reason {
            case "root missing": return ContractCopy.watchExplainRootMissing
            case "root is not a directory": return ContractCopy.watchExplainRootNotADirectory
            case "root unreadable": return ContractCopy.watchExplainRootUnreadable
            case "folder marker missing": return ContractCopy.watchExplainMarkerMissing
            case nil: return ContractCopy.watchExplainError
            case let other?: return other
            }
        default:
            return nil
        }
    }
}
