import Foundation
import Testing
@testable import SyncdenKit

/// A transport no store in these tests reaches: they only read state set
/// on them.
private final class UnusedTransport: IPCTransport, @unchecked Sendable {
    func send(_ request: IPCRequest) async throws -> IPCReply {
        IPCReply(status: 503, body: Data())
    }
}

/// The stores a board reads, with nothing loaded.
@MainActor
private struct Stores {
    let config: ConfigStore
    let relay: RelayStore
    let queue: QueueStore
    let watchStatus: WatchStatusStore
    let billing: BillingStore
    let summary: SummaryStore

    init() {
        let client = IPCClient(transport: UnusedTransport())
        let bus = EventBus()
        config = ConfigStore(client: client, bus: bus)
        relay = RelayStore(client: client, bus: bus)
        queue = QueueStore(client: client, bus: bus)
        watchStatus = WatchStatusStore(client: client, bus: bus)
        billing = BillingStore(client: client, relay: relay, visibility: AlwaysVisible())
        summary = SummaryStore(client: client, bus: bus, config: config)
    }

    func board(_ host: StatusBoard.Host = .phone) -> StatusBoard {
        StatusBoard(
            host: host, config: config, relay: relay, queue: queue, watchStatus: watchStatus,
            billing: billing, summary: summary
        )
    }

    func folders(_ ids: String..., damage: ConfigDamage? = nil) {
        config.config = ConfigResponse(
            folders: ids.map { FolderInfo(id: $0, path: "/f/\($0)", description: "", ignore: [], mode: .except, include: []) },
            global_ignore: [],
            damage: damage
        )
    }

    func relay(_ status: String, error: RelayErrorInfo? = nil) {
        relay.status = RelayStatusInfo(
            status: status, device_id: "d1", relay_url: "https://relay.example", last_sync: nil,
            offline_reason: nil, offline_since: nil, error: error, peer_count: 0, authenticated: true,
            max_file_size: nil, upgrade_raises_max_file_size: true, user_email: nil, user_name: nil
        )
    }

    func upload(_ folder: String, status: FileStatus, reason: FailReason? = nil) {
        queue.items.append(PendingUpload(
            folder_id: folder, file_path: "a\(queue.items.count).md", old_path: nil, event_type: .modified,
            file_identity_id: "i\(queue.items.count)", file_hash: nil, file_size: 1, status: status,
            fail_reason: reason, updated_at: "2026-10-24T00:00:00Z"
        ))
    }
}

@MainActor
private final class AlwaysVisible: AppPresence {
    var visible: Bool { true }
    func onChange(_ observer: @escaping @MainActor () -> Void) {}
    func onActivate(_ observer: @escaping @MainActor () -> Void) {}
}

@MainActor @Test func anErrorGivesTheDotTheErrorTone() {
    let stores = Stores()
    stores.folders("notes")
    stores.relay("connected")
    stores.upload("notes", status: .errorUpload, reason: .relayRejected)
    #expect(stores.board().dot == .error)
}

@MainActor @Test func aWarningGivesTheDotTheWarningTone() {
    let stores = Stores()
    stores.folders("notes")
    stores.relay("connected")
    stores.upload("notes", status: .errorUpload, reason: .fileTooLarge)
    #expect(stores.board().dot == .warning)
}

@MainActor @Test func filesMovingGiveTheDotTheBusyTone() {
    let stores = Stores()
    stores.folders("notes")
    stores.relay("connected")
    stores.upload("notes", status: .uploading)
    #expect(stores.board().dot == .busy)
}

@MainActor @Test func reachingTheRelayGivesTheDotTheBusyTone() {
    let stores = Stores()
    stores.relay("connecting")
    #expect(stores.board().dot == .busy)
}

@MainActor @Test func anUpToDateAppHasNoDot() {
    let stores = Stores()
    stores.folders("notes")
    stores.relay("connected")
    #expect(stores.board().dot == nil)
}

@MainActor @Test func goingOfflineIsTheNotice() {
    let stores = Stores()
    stores.folders("notes")
    stores.relay("offline")
    #expect(stores.board().notice?.id == "offline")
}

@MainActor @Test func aFolderOwnIssueIsNoNotice() {
    let stores = Stores()
    stores.folders("notes")
    stores.relay("connected")
    stores.upload("notes", status: .errorUpload, reason: .relayRejected)
    #expect(stores.board().notice == nil)
}

@MainActor @Test func theNoticeIsTheMostUrgentAppWideIssue() {
    let stores = Stores()
    stores.folders("notes")
    stores.relay("error", error: RelayErrorInfo(code: "unauthorized", message: "", detail: ""))
    stores.upload("notes", status: .errorUpload, reason: .relayRejected)
    #expect(stores.board().notice?.id == "account")
}

@MainActor @Test func thePhoneOffersNoActionForADamagedConfiguration() {
    let stores = Stores()
    stores.folders(damage: ConfigDamage(path: "/c/sync-folders.yaml", reason: .unparseable, detail: "line 3"))
    let issue = stores.board().issues.first
    #expect(issue?.id == "configDamaged")
    #expect(stores.board(.phone).card(issue).action == nil)
    #expect(stores.board(.desktop).card(issue).action == .openConfigFile(path: "/c/sync-folders.yaml"))
}

@MainActor @Test func thePhoneOffersNoUpgradeBesideTooLargeFiles() {
    let stores = Stores()
    stores.folders("notes")
    stores.relay("connected")
    stores.upload("notes", status: .errorUpload, reason: .fileTooLarge)
    let issue = stores.board().issues.first
    #expect(stores.board(.phone).card(issue).secondaryAction == nil)
    #expect(stores.board(.desktop).card(issue).secondaryAction == .managePlan)
    #expect(stores.board(.phone).card(issue).body.hasPrefix(ContractCopy.homeTooLargeBodyUpgrade))
}

@MainActor @Test func aPickedIssueTakesTheCardWhileItLasts() {
    let stores = Stores()
    stores.folders("notes")
    stores.relay("offline")
    stores.upload("notes", status: .errorUpload, reason: .fileTooLarge)
    #expect(stores.board().focused(picked: nil)?.id == "offline")
    #expect(stores.board().focused(picked: "tooLarge")?.id == "tooLarge")
    #expect(stores.board().focused(picked: "paused")?.id == "offline")
}
