import Foundation

/// The app's status, judged from the stores: the current issues, most
/// urgent first, what the app is doing when none needs the user, and what
/// Home's status card, the status line and the facts line say about them.
@MainActor
public struct StatusBoard {
    /// What the app around the board can do. The desktop opens a damaged
    /// configuration file and offers a too-large file's plan upgrade as a
    /// second action; the phone keeps its configuration in the app's own
    /// files and has Manage plan on its Account tab.
    public enum Host: Sendable {
        case desktop
        case phone
    }

    private let host: Host
    private let config: ConfigStore
    private let relay: RelayStore
    private let queue: QueueStore
    private let watchStatus: WatchStatusStore
    private let billing: BillingStore
    private let summary: SummaryStore
    private let versionMismatch: VersionMismatch?

    public init(
        host: Host,
        config: ConfigStore,
        relay: RelayStore,
        queue: QueueStore,
        watchStatus: WatchStatusStore,
        billing: BillingStore,
        summary: SummaryStore,
        versionMismatch: VersionMismatch? = nil
    ) {
        self.host = host
        self.config = config
        self.relay = relay
        self.queue = queue
        self.watchStatus = watchStatus
        self.billing = billing
        self.summary = summary
        self.versionMismatch = versionMismatch
    }

    /// Every current issue, most urgent first.
    public var issues: [Issue] {
        var list: [Issue] = []
        if let damage = config.damage { list.append(.configDamaged(damage)) }
        if let versionMismatch { list.append(.relaunch(versionMismatch)) }
        let connection = relay.status
        if connection?.status == "error" { list.append(.account(connection?.error)) }
        let unavailable = folderIds(watching: "error")
        if !unavailable.isEmpty { list.append(.foldersUnavailable(unavailable)) }
        let counts = queue.counts
        if let connection, connection.status == "offline" {
            // A file too large for the plan does not go when the connection
            // comes back, so it is not among the changes waiting for it.
            list.append(.offline(reason: connection.offline_reason, since: connection.offline_since,
                                 waiting: queue.totalQueued - counts.tooLarge))
        }
        if counts.storageFull > 0 { list.append(.storageFull(count: counts.storageFull)) }
        if counts.failed > 0 {
            list.append(.failed(count: counts.failed, folders: inConfigOrder(queue.failedFolders)))
        }
        if counts.tooLarge > 0 {
            list.append(.tooLarge(count: counts.tooLarge, folders: inConfigOrder(queue.tooLargeFolders)))
        }
        let paused = folderIds(watching: "paused")
        if !paused.isEmpty { list.append(.paused(paused)) }
        // Every plan's: a paid account near its quota moves up or frees room
        // like a free one. A storage the relay already reports full says it
        // instead.
        if counts.storageFull == 0 && billing.storageWarning {
            list.append(.storageAlmostFull(percent: Int(billing.storagePercent.rounded())))
        }
        return list
    }

    public var calmState: CalmState {
        if config.folders.isEmpty { return .noFolders }
        switch relay.status?.status {
        case "connected":
            // Every listed row but the retrying and too-large ones, which are
            // issues.
            let moving = queue.counts.moving
            return moving > 0 ? .syncing(files: moving) : .upToDate
        case "connecting":
            return .connecting
        default:
            return .disconnected
        }
    }

    public var statusLine: StatusLine {
        let current = issues
        if let top = current.first {
            let text = current.count > 1
                ? fillCopy(ContractCopy.statusMore, ["status": short(top), "count": "\(current.count - 1)"])
                : short(top)
            return StatusLine(text: text, tone: top.isError ? .error : .warning)
        }
        switch calmState {
        case .noFolders:
            return StatusLine(text: ContractCopy.statusNoFolders, tone: .quiet)
        case let .syncing(files):
            return StatusLine(text: syncingWords(files), tone: .busy)
        case .upToDate:
            return StatusLine(text: ContractCopy.statusUpToDate, tone: .fine)
        case .connecting:
            return StatusLine(text: ContractCopy.relayPillConnecting, tone: .busy)
        case .disconnected:
            return StatusLine(text: ContractCopy.relayPillDisconnected, tone: .quiet)
        }
    }

    /// An issue's few words, its folders by name.
    public func short(_ issue: Issue) -> String {
        issue.short(name: config.name(of:))
    }

    /// The issue Home's card shows: the one the user picked (`picked`, an
    /// `Issue.id`) while it lasts, else the most urgent.
    public func focused(picked: String?) -> Issue? {
        let current = issues
        return current.first { $0.id == picked } ?? current.first
    }

    /// The phone's Home tab dot: the top issue's tone, or the busy tone while
    /// files move or the relay is being reached; none otherwise.
    public var dot: StatusTone? {
        if let top = issues.first { return top.isError ? .error : .warning }
        if case .syncing = calmState { return .busy }
        return relay.status?.status == "connecting" ? .busy : nil
    }

    /// The issue the phone's slim notice shows away from Home: the most
    /// urgent one that stops every folder. A folder's own issue shows on its
    /// folder instead, and the storage refusing uploads stops no download
    /// and no folder's watch, so Home's dot and card say it.
    public var notice: Issue? {
        issues.first { issue in
            switch issue {
            case .configDamaged, .account, .offline: true
            case .relaunch, .foldersUnavailable, .storageFull, .failed, .tooLarge, .paused, .storageAlmostFull: false
            }
        }
    }

    /// "4 folders · 319 files · 283.5 MB": the configured folders, and every
    /// folder's files and bytes once the summary has them.
    public var facts: [String] {
        var parts = [folderCount(config.folders.count)]
        if let totals = summary.totals {
            parts.append(fileCount(Int(totals.files)))
            parts.append(formatSize(totals.size))
        }
        return parts
    }

    /// The card for an issue, or for the calm state when there is none.
    public func card(_ issue: Issue?) -> StatusCardContent {
        guard let issue else { return calmCard }
        switch issue {
        case let .configDamaged(damage):
            return StatusCardContent(
                tone: .error, icon: .configFile, title: ConfigDamageCopy.headline,
                body: "\(ConfigDamageCopy.body(damage.reason)) \(ConfigDamageCopy.preserved)",
                detail: "\(damage.path)\n\(damage.detail)",
                action: host == .desktop ? .openConfigFile(path: damage.path) : nil, showsFacts: false)
        case let .relaunch(mismatch):
            return StatusCardContent(
                tone: .warning, icon: .refresh, title: ContractCopy.homeRelaunchTitle,
                body: fillCopy(ContractCopy.homeRelaunchBody, ["app": mismatch.gui, "service": mismatch.daemon]),
                action: .relaunch)
        case let .account(error):
            return accountCard(error)
        case let .foldersUnavailable(ids):
            if ids.count == 1 {
                let watch = watchStatus.watch(for: ids[0])
                return StatusCardContent(
                    tone: .error, icon: .folder, title: short(issue),
                    body: WatchStatusCopy.explanation(status: "error", reason: watch?.reason)
                        ?? ContractCopy.watchExplainError,
                    detail: config.folders.first { $0.id == ids[0] }?.path,
                    action: .showFolder(ids[0]))
            }
            return StatusCardContent(
                tone: .error, icon: .folder, title: short(issue),
                body: ContractCopy.homeFoldersUnavailableBody, notes: affects(ids))
        case let .offline(reason, since, waiting):
            var parts: [String] = []
            if let since = RelayCopy.offlineSince(since) {
                parts.append(fillCopy(ContractCopy.homeOfflineSince, ["time": since]))
            }
            if waiting > 0 {
                parts.append(waiting == 1
                    ? ContractCopy.homeChangeWaiting
                    : fillCopy(ContractCopy.homeChangesWaiting, ["count": "\(waiting)"]))
            }
            let server = reason == "server"
            return StatusCardContent(
                tone: .warning, icon: .cloud,
                title: server ? ContractCopy.homeOfflineTitleServer : ContractCopy.homeOfflineTitleOther,
                body: server ? ContractCopy.homeOfflineBodyServer : ContractCopy.homeOfflineBodyOther,
                notes: parts.isEmpty ? [] : [parts.joined(separator: " · ")])
        case .storageFull:
            return StatusCardContent(
                tone: .error, icon: .cloud, title: ContractCopy.homeStorageFullTitle,
                body: ContractCopy.homeStorageFullBody, action: .managePlan)
        case let .failed(count, folders):
            return StatusCardContent(
                tone: .error, icon: .alert, title: short(issue), body: ContractCopy.homeFailedBody,
                notes: affects(folders), action: .showFiles(count: count))
        case let .tooLarge(count, folders):
            return tooLargeCard(title: short(issue), count: count, folders: folders)
        case let .paused(ids):
            return StatusCardContent(
                tone: .warning, icon: .pause,
                title: ids.count == 1
                    ? fillCopy(ContractCopy.homePausedTitleOne, ["name": config.name(of: ids[0])])
                    : fillCopy(ContractCopy.homePausedTitleMany, ["count": "\(ids.count)"]),
                body: ids.count == 1
                    ? ContractCopy.homePausedBodyOne
                    : fillCopy(ContractCopy.homePausedBodyMany, ["names": joinNames(ids.map(config.name(of:)))]),
                action: .resume(ids))
        case let .storageAlmostFull(percent):
            let me = billing.me
            return StatusCardContent(
                tone: .warning, icon: .cloud, title: ContractCopy.homeStorageTitle,
                body: fillCopy(ContractCopy.homeStorageBody, [
                    "percent": "\(percent)",
                    "quota": formatSize(me?.storage_bytes_quota ?? 0),
                    "plan": planTitle(name: me?.plan_name ?? "", id: me?.plan_id ?? ""),
                ]),
                action: .managePlan)
        }
    }

    private var calmCard: StatusCardContent {
        switch calmState {
        case .noFolders:
            return StatusCardContent(
                tone: .quiet, icon: .folder, title: ContractCopy.homeNothingYetTitle,
                body: ContractCopy.homeNothingYetBody, showsFacts: false)
        case let .syncing(files):
            return StatusCardContent(
                tone: .busy, icon: .sync, title: syncingWords(files), body: queue.summary, showsProgress: true)
        case .upToDate:
            let count = config.folders.count
            return StatusCardContent(
                tone: .fine, icon: .check, title: ContractCopy.homeUpToDateTitle,
                body: count == 1
                    ? ContractCopy.homeUpToDateBodyOne
                    : fillCopy(ContractCopy.homeUpToDateBodyMany, ["count": "\(count)"]))
        case .connecting:
            return StatusCardContent(
                tone: .busy, icon: .sync, title: ContractCopy.relayPillConnecting,
                body: ContractCopy.homeConnectingBody)
        case .disconnected:
            return StatusCardContent(
                tone: .quiet, icon: .cloud, title: ContractCopy.relayPillDisconnected,
                body: ContractCopy.homeDisconnectedBody)
        }
    }

    /// A relay refusal in the card's words. The core's message is shown only
    /// for an error the app has no words of its own for.
    private func accountCard(_ error: RelayErrorInfo?) -> StatusCardContent {
        switch error?.code {
        case "unauthorized":
            return StatusCardContent(
                tone: .error, icon: .account, title: ContractCopy.homeSessionExpiredTitle,
                body: ContractCopy.homeSessionExpiredBody, action: .signInAgain)
        case "device_limit_exceeded":
            return StatusCardContent(
                tone: .error, icon: .device, title: ContractCopy.relayErrorHeadlineDeviceLimit,
                body: ContractCopy.homeDeviceLimitBody, action: .manageDevices)
        default:
            let message = error?.message ?? ""
            return StatusCardContent(
                tone: .error, icon: .alert, title: ContractCopy.relayErrorHeadlineOther,
                body: ContractCopy.homeRelayErrorBody, detail: message.isEmpty ? nil : message,
                action: .showConnection)
        }
    }

    /// Too-large files wait on this device. An upgrade is offered only when
    /// another plan would take a larger file, and the limit is named once a
    /// poll has published it.
    private func tooLargeCard(title: String, count: Int, folders: [String]) -> StatusCardContent {
        let upgrade = relay.upgradeRaisesMaxFileSize
        var body = upgrade ? ContractCopy.homeTooLargeBodyUpgrade : ContractCopy.homeTooLargeBody
        if let limit = relay.maxFileSize {
            body += " " + fillCopy(ContractCopy.homeTooLargeLimit, ["size": formatSize(limit)])
        }
        return StatusCardContent(
            tone: .warning, icon: .alert, title: title, body: body, notes: affects(folders),
            action: .showFiles(count: count),
            secondaryAction: upgrade && host == .desktop ? .managePlan : nil)
    }

    /// "Affects tesis and notes" when an issue touches some folders but not
    /// all; nothing when it touches every one, since the card says so.
    private func affects(_ ids: [String]) -> [String] {
        guard !ids.isEmpty, ids.count < config.folders.count else { return [] }
        return [fillCopy(ContractCopy.homeAffects, ["names": joinNames(ids.map(config.name(of:)))])]
    }

    private func syncingWords(_ files: Int) -> String {
        files == 1 ? ContractCopy.statusSyncingFile : fillCopy(ContractCopy.statusSyncingFiles, ["count": "\(files)"])
    }

    /// The configured folders among `ids`, in config order.
    private func inConfigOrder(_ ids: Set<String>) -> [String] {
        config.folders.map(\.id).filter(ids.contains)
    }

    /// The configured folders whose watch status is `status`, in config order.
    private func folderIds(watching status: String) -> [String] {
        config.folders.map(\.id).filter { watchStatus.statuses[$0]?.status == status }
    }
}
