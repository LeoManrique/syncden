import Foundation

// App-side conveniences over the GENERATED contract types (`Contract.swift`).
// The generated file is regenerated verbatim from the Rust crate, so anything
// SwiftUI needs beyond the wire shape (identity for `ForEach`, the queue rows'
// composite key) lives here.

extension FolderInfo: Identifiable {}
extension TrackedFile: Identifiable {}

extension AccountDevice: Identifiable {
    public var id: String { device_id }
}

extension FolderInfo {
    /// The name a folder goes by on screen: its description, else its id.
    public var name: String { description.isEmpty ? id : description }

    /// Which of the folder's files sync, as the rules editor holds them.
    public var rules: PatternRules { PatternRules(mode: mode, include: include, ignore: ignore) }
}

/// Which files sync, as saved: the mode, the include list (what Sync only
/// keeps) and the skip list (`ignore`). The global list is a skip list
/// alone: Sync everything except, no include lines.
public struct PatternRules: Equatable, Sendable {
    public var mode: FolderMode = .except
    public var include: [String] = []
    public var ignore: [String]

    public init(mode: FolderMode = .except, include: [String] = [], ignore: [String]) {
        self.mode = mode
        self.include = include
        self.ignore = ignore
    }
}

/// A web dashboard page the app links to: "Manage devices" opens `devices`,
/// "Manage plan" opens `plan`. The Tauri host's `DashboardPage` is the twin.
public enum DashboardPage: Sendable {
    case devices
    case plan

    public var path: String {
        switch self {
        case .devices: ContractPolicy.dashboardDevicesPath
        case .plan: ContractPolicy.dashboardPlanPath
        }
    }
}

/// A row of either queue list, keyed the way the queue store and its rows
/// identify it (`folder_id:file_identity_id`).
public protocol QueueRow: Decodable, Sendable {
    var queueKey: String { get }
}

extension PendingUpload: QueueRow {
    public var queueKey: String { "\(folder_id):\(file_identity_id)" }
}

extension PendingDownload: QueueRow {
    public var queueKey: String { "\(folder_id):\(file_identity_id)" }
}

/// One daemon event as the app-side bus carries it: the wire `type`, the raw
/// payload bytes, which each store decodes into the concrete contract type it
/// expects, and the daemon's bus `id`, which orders it against a snapshot's
/// `head_id`. `type` is a `String` (not `EventKind`) so the host-synthesized
/// `stream:resync` travels the same bus; a synthesized event has no `id`.
public struct DaemonEvent: Sendable {
    public let type: String
    public let payload: Data
    public var id: UInt64?

    public init(type: String, payload: Data, id: UInt64? = nil) {
        self.type = type
        self.payload = payload
        self.id = id
    }
}
