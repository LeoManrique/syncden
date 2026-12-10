import Foundation
import SyncdenKit

/// Where the core keeps its state: the folder configuration, this device's
/// identity and credentials, the ledger and its log.
enum ConfigDirectory {
    /// Library/Application Support/Syncden, created on first use and kept out
    /// of device backups: a restored backup on another phone would carry this
    /// one's identity.
    static func url() -> URL {
        var dir = URL.applicationSupportDirectory.appending(path: "Syncden", directoryHint: .isDirectory)
        do {
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            var values = URLResourceValues()
            values.isExcludedFromBackup = true
            try dir.setResourceValues(values)
        } catch {
            Log.error("config directory \(dir.path(percentEncoded: false)): \(error)")
        }
        return dir
    }
}
