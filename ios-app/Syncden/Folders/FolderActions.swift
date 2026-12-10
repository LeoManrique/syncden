import Foundation
import Observation
import SyncdenKit

/// What the phone does to its folder list: add, remove, and pick again after
/// access was lost, one at a time. Each keeps folder access in step with the
/// core's list, and reads the outcome from that list rather than the call's answer.
@Observable
final class FolderActions {
    private let config: ConfigStore
    private let access: FolderAccess
    /// An add, a removal or a pick-again is running.
    private(set) var busy = false
    /// The folder being picked again, and why the last try failed.
    private(set) var rejoining: String?
    private(set) var rejoinError: [String: String] = [:]

    init(config: ConfigStore, access: FolderAccess) {
        self.config = config
        self.access = access
    }

    /// Add `picked` as the folder `id` with the rules the form staged
    /// (`AddFolderRules.outgoing`). A failed add hands the access back to
    /// `picked`; the error is `config`'s add-form error.
    func add(id: String, picked: PickedFolder, description: String, rules: PatternRules, replace: Bool) async -> Bool {
        guard !busy else { return false }
        busy = true
        defer { busy = false }
        return await addKept(id: id, picked: picked, description: description, rules: rules, replace: replace)
    }

    /// Stop syncing the folder here; its files stay where they are.
    func remove(id: String) async -> Bool {
        guard !busy else { return false }
        busy = true
        defer { busy = false }
        return await removeForgotten(id: id)
    }

    /// Sync the folder `id` at `picked`, picked again after its access was
    /// lost: removed and added again under the same id, so it joins what the
    /// other devices hold and nothing is read as deleted.
    func rejoin(id: String, picked: PickedFolder) async {
        guard !busy, let folder = config.folders.first(where: { $0.id == id }) else {
            access.discard(picked)
            return
        }
        busy = true
        rejoining = id
        defer {
            busy = false
            rejoining = nil
        }
        rejoinError[id] = nil
        guard await removeForgotten(id: id) else {
            access.discard(picked)
            rejoinError[id] = config.mutationErrors[.folderRemoval(id)]
            config.dismissMutationError(.folderRemoval(id))
            return
        }
        guard await addKept(id: id, picked: picked, description: folder.description, rules: Self.asStored, replace: false) else {
            access.discard(picked)
            rejoinError[id] = PhoneCopy.rejoinFailed(config.mutationErrors[.addForm])
            config.dismissMutationError(.addForm)
            return
        }
    }

    func dismissRejoinError(_ id: String) {
        rejoinError[id] = nil
    }

    private func addKept(
        id: String, picked: PickedFolder, description: String, rules: PatternRules, replace: Bool
    ) async -> Bool {
        let id = id.trimmingCharacters(in: .whitespaces)
        if configured(id) {
            // Refused by the store before any request; the access of the
            // folder already under this id is not touched.
            return await config.addFolder(id: id, path: picked.path, description: description, rules: rules, replace: replace)
        }
        access.keep(picked, as: id)
        let answered = await config.addFolder(id: id, path: picked.path, description: description, rules: rules, replace: replace)
        await config.refresh()
        guard configured(id) else {
            access.unkeep(id, picked)
            return false
        }
        if !answered { config.dismissMutationError(.addForm) }
        return true
    }

    private func removeForgotten(id: String) async -> Bool {
        let answered = await config.removeFolder(id: id)
        if !answered { await config.refresh() }
        guard !configured(id) else { return false }
        if !answered { config.dismissMutationError(.folderRemoval(id)) }
        access.forget(id)
        return true
    }

    private func configured(_ id: String) -> Bool {
        config.folders.contains { $0.id == id }
    }

    /// No rules sent: a folder picked again keeps the ones stored for it.
    private static let asStored = PatternRules(ignore: [])
}
