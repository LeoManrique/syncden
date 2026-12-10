import Foundation

/// The app and its sync service are different builds: the payload of the
/// host's synthetic `daemon:version-mismatch` event.
public struct VersionMismatch: Codable, Equatable, Sendable {
    public let daemon: String
    public let gui: String

    public init(daemon: String, gui: String) {
        self.daemon = daemon
        self.gui = gui
    }
}

/// Something that needs the user. The cases are declared in rank order, most
/// urgent first, and `StatusBoard.issues` lists the current ones in that order.
/// Each carries what Home's status card says about it.
public enum Issue: Equatable, Sendable {
    /// The configuration file couldn't be used: no folder syncs until it is
    /// repaired.
    case configDamaged(ConfigDamage)
    /// The app and its sync service are different builds.
    case relaunch(VersionMismatch)
    /// The relay refused this device (an expired session, a plan limit or
    /// another terminal error): every folder stops.
    case account(RelayErrorInfo?)
    /// Folders whose location can't be watched, in config order.
    case foldersUnavailable([String])
    /// No connection; changes wait on this device and sync on their own
    /// later. `since` is the relay's RFC 3339 time, `waiting` the listed
    /// queue rows.
    case offline(reason: String?, since: String?, waiting: Int)
    /// Uploads the relay refuses because the account's storage is full; they
    /// keep retrying until there is room.
    case storageFull(count: Int)
    /// Files the sync service keeps retrying for another reason, and their
    /// folders in config order.
    case failed(count: Int, folders: [String])
    /// Uploads over the plan's per-file limit, parked on this device until
    /// they fit, and their folders in config order.
    case tooLarge(count: Int, folders: [String])
    /// Paused folders, in config order.
    case paused([String])
    /// The plan's storage is at or above the warning threshold.
    case storageAlmostFull(percent: Int)

    /// The issue's kind, kept while its data changes, so the card's focus
    /// stays on it.
    public var id: String {
        switch self {
        case .configDamaged: return "configDamaged"
        case .relaunch: return "relaunch"
        case .account: return "account"
        case .foldersUnavailable: return "foldersUnavailable"
        case .offline: return "offline"
        case .storageFull: return "storageFull"
        case .failed: return "failed"
        case .tooLarge: return "tooLarge"
        case .paused: return "paused"
        case .storageAlmostFull: return "storageAlmostFull"
        }
    }

    /// An error stops syncing or loses a file's change; a warning waits.
    public var isError: Bool {
        switch self {
        case .configDamaged, .account, .foldersUnavailable, .storageFull, .failed: return true
        case .relaunch, .offline, .tooLarge, .paused, .storageAlmostFull: return false
        }
    }

    /// The folders it touches, for the rows that fade on Home while the card
    /// shows it; nil when it is not about some folders (every folder stops,
    /// or none is involved).
    public var folderIds: [String]? {
        switch self {
        case let .foldersUnavailable(ids), let .failed(_, ids), let .tooLarge(_, ids), let .paused(ids): return ids
        case .configDamaged, .relaunch, .account, .offline, .storageFull, .storageAlmostFull: return nil
        }
    }

    /// The few words the status line and the card's "Also" line say about
    /// it, `name` giving a folder's name from its id.
    public func short(name: (String) -> String) -> String {
        switch self {
        case .configDamaged:
            return ContractCopy.statusConfigDamaged
        case .relaunch:
            return ContractCopy.statusRelaunch
        case let .account(error):
            return RelayCopy.errorPillLabel(error?.code)
        case let .foldersUnavailable(ids):
            return ids.count == 1
                ? fillCopy(ContractCopy.statusFolderUnavailable, ["name": name(ids[0])])
                : fillCopy(ContractCopy.statusFoldersUnavailable, ["count": "\(ids.count)"])
        case let .offline(reason, _, _):
            return RelayCopy.offlinePillLabel(reason)
        case .storageFull:
            return ContractCopy.statusStorageFull
        case let .failed(count, _):
            return count == 1
                ? ContractCopy.statusFileFailed
                : fillCopy(ContractCopy.statusFilesFailed, ["count": "\(count)"])
        case let .tooLarge(count, _):
            return count == 1
                ? ContractCopy.statusFileTooLarge
                : fillCopy(ContractCopy.statusFilesTooLarge, ["count": "\(count)"])
        case let .paused(ids):
            return ids.count == 1
                ? fillCopy(ContractCopy.statusFolderPaused, ["name": name(ids[0])])
                : fillCopy(ContractCopy.statusFoldersPaused, ["count": "\(ids.count)"])
        case let .storageAlmostFull(percent):
            return fillCopy(ContractCopy.statusStorageAlmostFull, ["percent": "\(percent)"])
        }
    }
}

/// A button that fixes an issue. Home's status card performs it.
public enum IssueAction: Equatable, Sendable {
    case openConfigFile(path: String)
    case relaunch
    /// Signs out, so the sign-in screen opens.
    case signInAgain
    /// The web dashboard's devices.
    case manageDevices
    /// The web dashboard's Plan & billing page.
    case managePlan
    /// Settings, whose Connection card shows a relay error's details.
    case showConnection
    /// Sync details, where the retrying and too-large files are.
    case showFiles(count: Int)
    /// The page of a folder that isn't syncing.
    case showFolder(String)
    case resume([String])

    public var label: String {
        switch self {
        case .openConfigFile: return ConfigDamageCopy.cta
        case .relaunch: return ContractCopy.homeRelaunchAction
        case .signInAgain: return ContractCopy.homeSignInAgain
        case .manageDevices: return ContractCopy.homeManageDevices
        case .managePlan: return ContractCopy.homeManagePlan
        case .showConnection: return ContractCopy.homeShowConnection
        case let .showFiles(count): return count == 1 ? ContractCopy.homeShowFile : ContractCopy.homeShowFiles
        case .showFolder: return ContractCopy.homeShowFolder
        case .resume: return ContractCopy.homeResume
        }
    }
}

/// How a status reads: an error or a warning for an issue; `busy` while
/// connecting or while files move (a spinner instead of a mark); `fine` when
/// up to date; `quiet` with nothing to judge (no folder, or no connection
/// attempt). The status line and the status card share it.
public enum StatusTone: Sendable {
    case error, warning, busy, fine, quiet
}

/// What the app is doing when no issue needs the user, in the order it is
/// judged. The status line and the status card both say it.
public enum CalmState: Equatable, Sendable {
    case noFolders
    /// Listed queue rows that are neither retrying nor too large.
    case syncing(files: Int)
    case upToDate
    case connecting
    /// Not connected and not trying.
    case disconnected
}

/// The app's one status line, under the sidebar's brand: the top issue in a
/// few words, or what the app is doing.
public struct StatusLine: Equatable, Sendable {
    public let text: String
    public let tone: StatusTone
}

/// What Home's status card says: an issue, or the calm state, in the same
/// box.
public struct StatusCardContent: Equatable, Sendable {
    public let tone: StatusTone
    public let icon: IconName
    public let title: String
    public let body: String
    /// A muted technical line (a path, the daemon's own error).
    public var detail: String?
    /// Muted plain lines: since when, how much waits, which folders.
    public var notes: [String] = []
    public var action: IssueAction?
    /// A second way out, under the main one.
    public var secondaryAction: IssueAction?
    /// The indeterminate bar and the Details link, while files move.
    public var showsProgress = false
    /// The facts line under the divider; hidden while nothing can be
    /// counted (no folder, or a configuration that couldn't be read).
    public var showsFacts = true
}
