import Foundation
import Observation

/// One list of Activity rows, newest first: every folder's, or one folder's.
/// A read fetches the newest `activityRingCap` rows of the feed's folder; the
/// owning store feeds in live `file:event`s. A read never drops a live row the
/// daemon has not saved yet.
@MainActor @Observable
public final class EventFeed {
    private let client: IPCClient
    // Lazy: a stored-property initializer cannot capture `self`.
    @ObservationIgnored private lazy var chain = ReloadChain { [weak self] silent in
        await self?.fetch(silent: silent)
    }

    /// The folder read; nil for every folder.
    public private(set) var folder: String?
    public private(set) var events: [FileEventInfo] = []
    /// Whether a read of the current folder has landed.
    public private(set) var loaded = false
    public private(set) var loading = false
    /// The current folder has never loaded and its last read failed.
    public private(set) var failed = false
    /// The live rows that arrived while a read was out, oldest first.
    @ObservationIgnored private var arrivals: [FileEventInfo]?
    /// Moves on every folder switch and every Clear, so a read sent before
    /// either never lands over it.
    @ObservationIgnored private var epoch = 0

    public init(client: IPCClient) {
        self.client = client
    }

    /// Reads `folder` from now on. Another folder's rows leave at once; the
    /// same folder's stay while a quiet read brings them up to date.
    public func show(_ folder: String?) async {
        if folder != self.folder {
            self.folder = folder
            events = []
            loaded = false
            failed = false
            epoch += 1
        }
        await load(silent: loaded)
    }

    /// A quiet re-read, for a resync and for Resume.
    public func reload() {
        Task { await load(silent: true) }
    }

    /// The failed card's Retry.
    public func retry() async {
        await load(silent: false)
    }

    /// A live row, in front of the list when it belongs to the feed's folder.
    public func receive(_ event: FileEventInfo) {
        guard matches(event), !events.contains(where: { $0.event_id == event.event_id }) else { return }
        arrivals?.append(event)
        events.insert(event, at: 0)
        let cap = ContractPolicy.activityRingCap
        if events.count > cap { events.removeLast(events.count - cap) }
    }

    /// Whether `event` is one of the feed's folder's.
    public func matches(_ event: FileEventInfo) -> Bool {
        folder == nil || event.sync_folder == folder
    }

    /// A Clear landed: nothing is left to show, and a read already out holds
    /// rows the daemon no longer has. The feed counts as read: the daemon
    /// holds nothing for it now.
    public func empty() {
        events = []
        arrivals = arrivals.map { _ in [] }
        epoch += 1
        loaded = true
        failed = false
    }

    private func load(silent: Bool) async {
        if !silent { loading = true }
        await chain.request(silent: silent)
        if !silent { loading = false }
    }

    private func fetch(silent: Bool) async {
        let folder = self.folder
        let epoch = self.epoch
        arrivals = []
        defer { arrivals = nil }
        do {
            let rows = try await client.getRecentEvents(limit: ContractPolicy.activityRingCap, folder: folder)
            guard epoch == self.epoch else { return }
            let merged = Array((unsaved(read: rows) + rows).prefix(ContractPolicy.activityRingCap))
            // Diff-guarded: an unchanged read leaves the list, and every
            // unfolded group, alone.
            if merged != events { events = merged }
            loaded = true
            failed = false
        } catch {
            Log.warn("activity refresh \(folder ?? "all"): \(error)")
            if epoch == self.epoch, !loaded { failed = true }
        }
    }

    /// The listed rows a read does not hold that are still live: the daemon
    /// publishes a local change before saving it, so a read can miss rows
    /// already on screen. Those that arrived during the read stay, and so
    /// do those newer than the read's newest; older ones left the ring.
    private func unsaved(read rows: [FileEventInfo]) -> [FileEventInfo] {
        let read = Set(rows.map(\.event_id))
        let arrived = Set((arrivals ?? []).map(\.event_id))
        let cutoff = rows.first.map(ActivityGrouping.date)
        return events.filter { event in
            guard !read.contains(event.event_id) else { return false }
            if arrived.contains(event.event_id) { return true }
            guard let cutoff else { return false }
            return ActivityGrouping.date(event) >= cutoff
        }
    }
}

/// The Activity page: its feed, filtered to one folder or none, kept current
/// by `file:event`. Pause freezes the list and only counts arrivals
/// (`pendingCount`); Resume re-reads. Clear empties what the filter shows.
@MainActor @Observable
public final class ActivityStore {
    private let client: IPCClient
    private let bus: EventBus
    public let feed: EventFeed

    public private(set) var paused = false
    /// Changes that arrived while paused; the paused line's "N new", reset on
    /// Resume and by a filter change.
    public private(set) var pendingCount = 0
    public private(set) var clearing = false
    /// A refused Clear, under the header, until the next Clear or filter.
    public private(set) var clearError: String?

    public init(client: IPCClient, bus: EventBus) {
        self.client = client
        self.bus = bus
        feed = EventFeed(client: client)
    }

    /// The folder the page is filtered to; nil for every folder.
    public var folder: String? { feed.folder }

    public func start() {
        Task { await feed.show(nil) }
        bus.subscribe(.fileEvent) { [weak self] data in
            guard let self else { return }
            let event = decode(FileEventInfo.self, data)
            if paused {
                // An unreadable row can't be filtered, so it counts.
                if event.map(feed.matches) ?? true { pendingCount += 1 }
                return
            }
            // A row that does not decode triggers a re-read instead of a drop.
            guard let event else { feed.reload(); return }
            feed.receive(event)
        }
        // A dropped or missed live stream heals from the durable ring. While
        // paused the list stays frozen; Resume re-reads anyway.
        bus.subscribe(EventBus.resyncEventName) { [weak self] _ in
            guard let self, !paused else { return }
            feed.reload()
        }
    }

    /// The folder filter: every folder (nil) or one. A paused page stays
    /// paused, on the new folder's rows.
    public func show(folder: String?) {
        guard folder != feed.folder else { return }
        pendingCount = 0
        clearError = nil
        Task { await feed.show(folder) }
    }

    /// A filter on a folder the config no longer lists falls back to every
    /// folder.
    public func forgetFolders(except ids: Set<String>) {
        if let folder = feed.folder, !ids.contains(folder) { show(folder: nil) }
    }

    public func togglePaused() {
        if paused {
            paused = false
            pendingCount = 0
            feed.reload()
        } else {
            paused = true
        }
    }

    /// Empties what the filter shows. A refusal keeps the list and says why
    /// under the header. Allowed while paused.
    public func clear() async {
        guard !clearing else { return }
        clearing = true
        clearError = nil
        defer { clearing = false }
        let folder = feed.folder
        do {
            try await client.clearEvents(folder: folder)
            // The filter moved during the round trip: the new folder's read
            // may predate the Clear.
            guard folder == feed.folder else { feed.reload(); return }
            feed.empty()
            pendingCount = 0
        } catch {
            Log.error("activity clear \(folder ?? "all"): \(error)")
            if folder == feed.folder {
                clearError = fillCopy(ContractCopy.activityClearFailed, ["detail": IPCError.userDetail(of: error)])
            }
        }
    }
}

/// The open folder page's Changes tab: that folder's feed, read when the tab
/// opens and kept current while it shows. It never pauses.
@MainActor @Observable
public final class ChangesStore {
    private let bus: EventBus
    public let feed: EventFeed
    /// The folder whose Changes tab shows; nil while none does.
    public private(set) var folderId: String?

    public init(client: IPCClient, bus: EventBus) {
        self.bus = bus
        feed = EventFeed(client: client)
    }

    public func start() {
        bus.subscribe(.fileEvent) { [weak self] data in
            guard let self, folderId != nil else { return }
            guard let event = decode(FileEventInfo.self, data) else { feed.reload(); return }
            feed.receive(event)
        }
        bus.subscribe(EventBus.resyncEventName) { [weak self] _ in
            guard let self, folderId != nil else { return }
            feed.reload()
        }
    }

    /// The tab appeared for `folderId`.
    public func open(_ folderId: String) async {
        self.folderId = folderId
        await feed.show(folderId)
    }

    /// The tab went away. A tab of another folder that opened since keeps
    /// the store.
    public func close(_ folderId: String) {
        if self.folderId == folderId { self.folderId = nil }
    }
}
