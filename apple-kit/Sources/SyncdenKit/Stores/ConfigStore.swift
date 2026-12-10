import Foundation
import Observation

/// The daemon's folder config: the gating first load, the `config:changed`
/// pushes, and every folder mutation with its message slot.
@MainActor @Observable
public final class ConfigStore {
    private let client: IPCClient
    private let bus: EventBus

    public var config: ConfigResponse? {
        didSet {
            revision += 1
            pruneMutationErrors()
            changeObservers.forEach { $0() }
        }
    }
    /// Counts every write of `config`, an unchanged one included.
    public private(set) var revision = 0
    public var loading = true
    public var error: String?

    /// One message per target: set by a failed mutation, cleared by the next
    /// attempt on the target, by a dismissal, or when its folder leaves the
    /// config. A `config:changed` does not clear it.
    public var mutationErrors: [MutationTarget: String] = [:]

    /// The targets with a request in flight; the screen disables their
    /// controls.
    public var inFlight: Set<MutationTarget> = []

    @ObservationIgnored private var changeObservers: [@MainActor () -> Void] = []

    public init(client: IPCClient, bus: EventBus) {
        self.client = client
        self.bus = bus
    }

    public var folders: [FolderInfo] { config?.folders ?? [] }

    /// Called after every write of `config`: the first load, a push, a
    /// re-read. The stores that keep something per folder follow it.
    public func onChange(_ observer: @escaping @MainActor () -> Void) {
        changeObservers.append(observer)
    }

    /// The name a folder goes by on screen; its id when the config does not
    /// list it.
    public func name(of id: String) -> String {
        folders.first { $0.id == id }?.name ?? id
    }
    public var globalIgnore: [String] { config?.global_ignore ?? [] }

    /// Set only while the daemon holds a `sync-folders.yaml` it could not
    /// read; `folders` is then empty because the file was not read.
    public var damage: ConfigDamage? { config?.damage }

    public func isBusy(_ target: MutationTarget) -> Bool { inFlight.contains(target) }

    public func start() {
        bus.subscribe(.configChanged) { [weak self] data in
            guard let self else { return }
            if let cfg = decode(ConfigResponse.self, data) { self.config = cfg }
            else { Task { await self.refresh() } }
        }
        bus.subscribe(EventBus.resyncEventName) { [weak self] _ in
            Task { await self?.refresh() }
        }
        Task { await loadInitial() }
    }

    /// The first load, which gates the whole UI: an unreachable daemon is
    /// retried until the contract's deadline (`firstLoad`), while an `.api`
    /// error surfaces at once.
    private func loadInitial() async {
        do {
            config = try await firstLoad { try await self.client.getConfig() }
            error = nil
        } catch {
            Log.error("config first load: \(error)")
            self.error = String(describing: error)
        }
        loading = false
    }

    /// The error card's Retry: the gating load again, spinner and all.
    public func retryInitialLoad() {
        loading = true
        error = nil
        Task { await loadInitial() }
    }

    /// A re-read. On failure it keeps the last-known config and sets `error`
    /// only when there is none. Never touches `loading`.
    public func refresh() async {
        do {
            config = try await client.getConfig()
            error = nil
        } catch {
            Log.warn("config refresh: \(error)")
            if config == nil { self.error = String(describing: error) }
        }
    }

    // MARK: mutations

    /// Adds the folder with its rules in one request. The id and path are
    /// trimmed, and an id already listed is refused before any request.
    /// `replace` makes the rules replace the folder's stored ones everywhere.
    public func addFolder(id: String, path: String, description: String, rules: PatternRules, replace: Bool) async -> Bool {
        let id = id.trimmingCharacters(in: .whitespaces)
        let path = path.trimmingCharacters(in: .whitespaces)
        guard claim(.addForm) else { return false }
        defer { release(.addForm) }
        if folders.contains(where: { $0.id == id }) {
            mutationErrors[.addForm] = MutationCopy.failed("add folder", MutationCopy.duplicateId)
            return false
        }
        return await attempt(.addForm, "add folder") {
            try await self.client.addFolder(id: id, path: path, description: description, rules: rules, replace: replace)
        }
    }

    /// A folder's stored rules, configured here or not (the add sheet's
    /// prefill); nil when the daemon could not answer.
    public func storedRules(of id: String) async -> FolderRulesResponse? {
        do {
            return try await client.folderRules(id: id)
        } catch {
            Log.warn("folder rules of \(id): \(error)")
            return nil
        }
    }

    /// Saves the folder's description, the name the page shows. A success
    /// re-reads the config before it returns.
    public func updateFolder(id: String, description: String) async -> Bool {
        await mutate(.folderName(id), "save the name") {
            try await self.client.updateFolder(id: id, description: description)
            await self.refresh()
        }
    }

    /// Removes the folder; re-reads on success like `updateFolder`.
    public func removeFolder(id: String) async -> Bool {
        await mutate(.folderRemoval(id), "remove folder") {
            try await self.client.removeFolder(id: id)
            await self.refresh()
        }
    }

    public func pauseFolder(id: String) async {
        await mutate(.folder(id), "pause folder") { try await self.client.pauseFolder(folderId: id) }
    }

    public func resumeFolder(id: String) async {
        await mutate(.folder(id), "resume folder") { try await self.client.resumeFolder(folderId: id) }
    }

    /// Pause all, Resume all and the status card's Resume: one request per
    /// folder, side by side, each failing on its own under its row.
    public func setPaused(_ ids: [String], _ paused: Bool) async {
        await withTaskGroup(of: Void.self) { group in
            for id in ids {
                group.addTask {
                    if paused { await self.pauseFolder(id: id) } else { await self.resumeFolder(id: id) }
                }
            }
        }
    }

    /// Saves a folder's whole rules, mode and both lists together, each list
    /// one pattern per line. Re-reads on success like `updateFolder`.
    public func saveFolderRules(folderId: String, _ rules: PatternRules) async -> Bool {
        await mutate(.folderRules(folderId), MutationCopy.savePatterns) {
            try await self.client.replaceFolderRules(folderId: folderId, rules: rules)
            await self.refresh()
        }
    }

    /// `saveFolderRules` for the skip list every folder shares.
    public func saveGlobalPatterns(_ lines: [String]) async -> Bool {
        await mutate(.globalPatterns, MutationCopy.savePatterns) {
            try await self.client.replaceGlobalIgnore(patterns: lines)
            await self.refresh()
        }
    }

    /// The user dismissed the affordance a message sits under (a cancelled
    /// delete confirm, a closed sheet): the message goes with it.
    public func dismissMutationError(_ target: MutationTarget) {
        mutationErrors[target] = nil
    }

    /// Drops the messages of folders the config no longer lists.
    private func pruneMutationErrors() {
        let ids = Set(folders.map(\.id))
        mutationErrors = mutationErrors.filter { target, _ in
            target.folderId.map(ids.contains) ?? true
        }
    }

    /// Runs one mutation for `target` under a claim. Returns whether the call
    /// succeeded.
    @discardableResult
    private func mutate(_ target: MutationTarget, _ action: String, _ call: () async throws -> Void) async -> Bool {
        guard claim(target) else { return false }
        defer { release(target) }
        return await attempt(target, action, call)
    }

    /// Claims `target` for one mutation: refused while a request is out on
    /// it, else marks it busy and clears its message. `release` ends the claim.
    private func claim(_ target: MutationTarget) -> Bool {
        guard !inFlight.contains(target) else { return false }
        inFlight.insert(target)
        mutationErrors[target] = nil
        return true
    }

    private func release(_ target: MutationTarget) {
        inFlight.remove(target)
    }

    /// One request under a claim on `target`. A rejection is logged and its
    /// message set; a timeout first re-reads the config, since the daemon may
    /// still have applied the change.
    private func attempt(
        _ target: MutationTarget, _ action: String,
        _ call: () async throws -> Void
    ) async -> Bool {
        do {
            try await call()
            return true
        } catch {
            Log.error("\(action): \(error)")
            if case .timeout? = error as? IPCError {
                await refresh()
                // A folder the re-read no longer lists takes no message.
                if let id = target.folderId, !folders.contains(where: { $0.id == id }) { return false }
            }
            mutationErrors[target] = MutationCopy.failed(action, IPCError.userDetail(of: error))
            return false
        }
    }
}

/// Where a config mutation's failure is shown: next to the control that
/// issued it. Each target is also its own busy flag.
public enum MutationTarget: Hashable {
    /// The Add folder sheet.
    case addForm
    /// A folder's Pause / Resume: its Home row and its page's header.
    case folder(String)
    /// A folder's name, on its Options tab.
    case folderName(String)
    /// A folder's own rules (mode, include and skip lists), on its Options tab.
    case folderRules(String)
    /// Removing a folder, on its Options tab.
    case folderRemoval(String)
    /// The global ignore-patterns card.
    case globalPatterns

    /// The folder the target belongs to, if any.
    public var folderId: String? {
        switch self {
        case let .folder(id), let .folderName(id), let .folderRules(id), let .folderRemoval(id): return id
        case .addForm, .globalPatterns: return nil
        }
    }
}

/// The config mutations' copy: "Couldn't <do>: <detail>".
public enum MutationCopy {
    public static func failed(_ action: String, _ detail: String) -> String { "Couldn't \(action): \(detail)" }
    /// An ignore list's Save; the daemon's detail names the refused line.
    public static let savePatterns = "save the patterns"
    /// The add form's one client-side refusal.
    public static let duplicateId = "a folder with this id already exists"
    /// Settings' start-at-login switch.
    public static let autostart = "change the start-at-login setting"
}
