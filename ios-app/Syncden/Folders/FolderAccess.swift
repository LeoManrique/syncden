import Foundation
import Observation
import SyncdenKit

/// One started access to a folder: the grant iOS adds to the process's
/// sandbox. Stopped once, however many owners let go of it.
final class FolderGrant {
    let url: URL
    private var active = true

    init(url: URL) {
        self.url = url
    }

    func stop() {
        guard active else { return }
        active = false
        url.stopAccessingSecurityScopedResource()
    }
}

/// A folder the user just picked, with its access started and its bookmark
/// made: kept under a folder id once the folder is added, given up if not.
struct PickedFolder {
    let grant: FolderGrant
    let bookmark: Data

    /// The path the core gets: the folder's own path, with no trailing slash.
    var path: String { FolderAccess.path(of: grant.url) }
}

/// The phone's access to the folders it syncs: one security-scoped bookmark
/// per folder id, kept in the core's directory and started once per process.
/// A folder whose bookmark no longer resolves gets no root, so the core holds it.
@Observable
final class FolderAccess {
    private let file: URL
    private var bookmarks: [String: Data] = [:]
    /// Whether the bookmarks file was read: until it is, it is never written,
    /// so a read that failed once cannot wipe the folders it holds.
    private var loaded = false
    /// The folders whose access this process holds, by folder id.
    private var granted: [String: FolderGrant] = [:]

    init(directory: URL) {
        file = directory.appending(path: "folder-access.plist")
        load()
    }

    /// Whether this process can reach the folder.
    func reaches(_ id: String) -> Bool { granted[id] != nil }

    /// The path of every folder this process can reach, by folder id, for the
    /// core's next boot. Bookmarks not resolved yet are tried again first.
    func roots() -> [String: String] {
        if !loaded { load() }
        for (id, bookmark) in bookmarks where granted[id] == nil {
            resolve(id, bookmark)
        }
        return granted.mapValues { Self.path(of: $0.url) }
    }

    /// Start the access the picker granted to `url` and bookmark it.
    func stage(_ url: URL) throws -> PickedFolder {
        guard url.startAccessingSecurityScopedResource() else {
            throw FolderAccessError.notGranted
        }
        let grant = FolderGrant(url: url)
        do {
            let bookmark = try url.bookmarkData(options: [], includingResourceValuesForKeys: nil, relativeTo: nil)
            return PickedFolder(grant: grant, bookmark: bookmark)
        } catch {
            grant.stop()
            throw error
        }
    }

    /// Keep a picked folder's access as the folder `id`'s, replacing any it
    /// had.
    func keep(_ picked: PickedFolder, as id: String) {
        if let held = granted[id], held !== picked.grant { held.stop() }
        granted[id] = picked.grant
        bookmarks[id] = picked.bookmark
        save()
    }

    /// Take back the keep of `picked` as the folder `id`, whose add failed:
    /// the access is the pick's again, still started, for another try or a
    /// discard. Nothing changes when `id` holds another grant.
    func unkeep(_ id: String, _ picked: PickedFolder) {
        guard granted[id] === picked.grant else { return }
        granted.removeValue(forKey: id)
        bookmarks.removeValue(forKey: id)
        save()
    }

    /// Give up a pick that no folder kept. A kept pick is the folder's, so
    /// this leaves it alone.
    func discard(_ picked: PickedFolder) {
        guard !granted.values.contains(where: { $0 === picked.grant }) else { return }
        picked.grant.stop()
    }

    /// Give up the folder `id`'s access: it is no longer synced here.
    func forget(_ id: String) {
        granted.removeValue(forKey: id)?.stop()
        guard bookmarks.removeValue(forKey: id) != nil else { return }
        save()
    }

    /// The path of a folder's URL, as the core stores it.
    nonisolated static func path(of url: URL) -> String {
        var path = url.standardizedFileURL.path(percentEncoded: false)
        while path.count > 1 && path.hasSuffix("/") { path.removeLast() }
        return path
    }

    private func resolve(_ id: String, _ bookmark: Data) {
        var stale = false
        let url: URL
        do {
            url = try URL(resolvingBookmarkData: bookmark, options: [], relativeTo: nil, bookmarkDataIsStale: &stale)
        } catch {
            Log.warn("folder \(id): its access could not be restored: \(error)")
            return
        }
        guard url.startAccessingSecurityScopedResource() else {
            Log.warn("folder \(id): its access was refused")
            return
        }
        granted[id] = FolderGrant(url: url)
        // A stale bookmark still resolves; one made now, while its access is
        // on, is what keeps it resolving.
        guard stale else { return }
        do {
            bookmarks[id] = try url.bookmarkData(options: [], includingResourceValuesForKeys: nil, relativeTo: nil)
            save()
        } catch {
            Log.warn("folder \(id): its access could not be renewed: \(error)")
        }
    }

    private func save() {
        guard loaded else {
            Log.error("folder access not saved: its file could not be read")
            return
        }
        do {
            let data = try PropertyListEncoder().encode(bookmarks)
            try data.write(to: file, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
        } catch {
            Log.error("folder access could not be saved: \(error)")
        }
    }

    /// Read the bookmarks file. One that cannot be read is tried again at the
    /// next boot; one that does not decode is moved aside. Bookmarks kept
    /// meanwhile win over the file's.
    private func load() {
        guard FileManager.default.fileExists(atPath: file.path(percentEncoded: false)) else {
            loaded = true
            return
        }
        let data: Data
        do {
            data = try Data(contentsOf: file)
        } catch {
            Log.error("folder access could not be read: \(error)")
            return
        }
        loaded = true
        let unsaved = !bookmarks.isEmpty
        do {
            let stored = try PropertyListDecoder().decode([String: Data].self, from: data)
            bookmarks = stored.merging(bookmarks) { _, kept in kept }
            if unsaved { save() }
        } catch {
            Log.error("folder access file is damaged and was moved aside: \(error)")
            let aside = file.appendingPathExtension("damaged")
            try? FileManager.default.removeItem(at: aside)
            try? FileManager.default.moveItem(at: file, to: aside)
        }
    }
}

enum FolderAccessError: LocalizedError {
    /// iOS did not start the access the picker granted.
    case notGranted

    var errorDescription: String? {
        switch self {
        case .notGranted: PhoneCopy.accessNotGranted
        }
    }
}
