import Foundation
import SyncdenKit

/// The app's file locations on macOS, the same ones the daemon computes.
/// `SYNCDEN_CONFIG_DIR` overrides the config directory (tests and development).
enum Paths {
    private static let configOverride = "SYNCDEN_CONFIG_DIR"

    /// `~/Library/Application Support/Syncden` (or the env override). Holds
    /// `daemon.sock`, `sync-folders.yaml`, `window-state.yaml` and both logs.
    static func configDir() -> URL {
        if let override = ProcessInfo.processInfo.environment[configOverride], !override.isEmpty {
            return URL(fileURLWithPath: override, isDirectory: true)
        }
        let appSupport = FileManager.default
            .urls(for: .applicationSupportDirectory, in: .userDomainMask)
            .first ?? FileManager.default.homeDirectoryForCurrentUser
                .appendingPathComponent("Library/Application Support")
        return appSupport.appendingPathComponent("Syncden", isDirectory: true)
    }

    /// The daemon's Unix domain socket: `<configdir>/daemon.sock`.
    static func socket() -> URL {
        configDir().appendingPathComponent("daemon.sock")
    }

    /// The daemon's folder config file, opened by `openConfigFile`.
    static func syncFolders() -> URL {
        configDir().appendingPathComponent("sync-folders.yaml")
    }

    /// The GUI's persisted window geometry file.
    static func windowState() -> URL {
        configDir().appendingPathComponent("window-state.yaml")
    }

    /// The GUI's log file, beside the daemon's log.
    static func guiLog() -> URL {
        configDir().appendingPathComponent(ContractPolicy.guiLogFile)
    }

    /// The daemon's log file, which Settings' Show logs reveals.
    static func daemonLog() -> URL {
        configDir().appendingPathComponent(ContractPolicy.daemonLogFile)
    }
}
